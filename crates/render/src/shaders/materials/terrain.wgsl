struct TerrainProjection {
    albedo: vec3<f32>,
    tangent_normal: vec3<f32>,
    roughness: f32,
    metallic: f32,
    specular: f32,
    reflectance: f32,
    occlusion: f32,
    height: f32,
}

struct TerrainCopies {
    a: vec2<f32>,
    b: vec2<f32>,
    part: f32,
}

fn terrain_copies(uv: vec2<f32>) -> TerrainCopies {
    let k = value_noise(uv * 0.37) * 8.0;
    let index = floor(k);
    return TerrainCopies(
        sin(vec2<f32>(3.0, 7.0) * index),
        sin(vec2<f32>(3.0, 7.0) * (index + 1.0)),
        smoothstep(0.4, 0.6, fract(k)),
    );
}

fn terrain_copies_part(part: f32, a: f32, b: f32) -> f32 {
    let between = 1.0 - abs(part * 2.0 - 1.0);
    return smoothstep(0.0, 1.0, saturate(part + (b - a) * 0.8 * between));
}

fn terrain_map(map: u32, uv: vec2<f32>, copies: TerrainCopies, uv_dx: vec2<f32>, uv_dy: vec2<f32>, layer: i32) -> vec4<f32> {
    let first = sample_pack_map(map, uv + select(copies.a, copies.b, copies.part >= 1.0), uv_dx, uv_dy, layer);
    if copies.part <= 0.0 || copies.part >= 1.0 {
        return first;
    }
    return mix(first, sample_pack_map(map, uv + copies.b, uv_dx, uv_dy, layer), copies.part);
}

const TERRAIN_GROWS: f32 = 3.3;
const TERRAIN_SIZES: i32 = 4;
const TERRAIN_GROWS_FROM: f32 = 60.0;

const TERRAIN_SIZES_SEEN: f32 = 1.5;

fn terrain_size(entry: MaterialEntry, view_distance: f32) -> f32 {
    if entry.relief.z <= 0.0 {
        return -0.5;
    }
    let size = log2(max(view_distance, 1.0) / TERRAIN_GROWS_FROM) / log2(TERRAIN_GROWS) + 0.5;
    return clamp(size, -0.5, f32(TERRAIN_SIZES - 1));
}

fn terrain_size_share(index: i32, size: f32) -> f32 {
    return max(1.0 - abs(f32(index) - size) / TERRAIN_SIZES_SEEN, 0.0);
}

const TERRAIN_HEIGHTS_TO: vec2<f32> = vec2<f32>(60.0, 110.0);
const TERRAIN_AXES_TO: vec2<f32> = vec2<f32>(45.0, 90.0);

fn terrain_axis_height(
    entry: MaterialEntry,
    world_pos: vec3<f32>,
    axis: vec3<f32>,
    view_distance: f32,
) -> f32 {
    let layer = i32(entry.slot);
    let tiling = pack_tiling(entry);
    let uv = source_material_uv(world_pos, axis) * tiling;
    let gradients = source_material_uv_gradients(world_pos, axis) * tiling;
    let h_dims = vec2<f32>(textureDimensions(t_pack_height));
    let h_dx = gradients.xy * h_dims;
    let h_dy = gradients.zw * h_dims;
    let h_lod = max(0.5 * log2(max(max(dot(h_dx, h_dx), dot(h_dy, h_dy)), 1.0)), 0.0);
    var copies = TerrainCopies(vec2<f32>(0.0), vec2<f32>(0.0), 0.0);
    if entry.relief.z > 0.0 {
        copies = terrain_copies(uv);
    }
    var height = 0.5;
    if copies.part <= 0.0 {
        height = textureSampleLevel(t_pack_height, s_material, uv + copies.a, layer, h_lod).r;
    } else if copies.part >= 1.0 {
        height = textureSampleLevel(t_pack_height, s_material, uv + copies.b, layer, h_lod).r;
    } else {
        let a = textureSampleLevel(t_pack_height, s_material, uv + copies.a, layer, h_lod).r;
        let b = textureSampleLevel(t_pack_height, s_material, uv + copies.b, layer, h_lod).r;
        let part = terrain_copies_part(copies.part, a, b);
        height = mix(a, b, part);
    }
    return mix(height, 0.5, smoothstep(TERRAIN_HEIGHTS_TO.x, TERRAIN_HEIGHTS_TO.y, view_distance));
}

fn terrain_base_axes(n: vec3<f32>, view_distance: f32) -> vec3<f32> {
    var weights = terrain_axes(n);
    let single = select(1.0, smoothstep(TERRAIN_AXES_TO.x, TERRAIN_AXES_TO.y, view_distance), screen_has(FRAME_TRIPLANAR));
    if single > 0.0 {
        let dominant = max(weights.x, max(weights.y, weights.z));
        var alone = smoothstep(vec3<f32>(dominant - 0.18), vec3<f32>(dominant), weights);
        alone /= max(alone.x + alone.y + alone.z, 1.0);
        weights = mix(weights, alone, single);
    }
    return weights;
}

fn terrain_material_axes_height(
    entry: MaterialEntry,
    world_pos: vec3<f32>,
    n: vec3<f32>,
    weights: vec3<f32>,
    view_distance: f32,
) -> vec4<f32> {
    if entry.model != MATERIAL_MODEL_PACK
        || (entry.flags & MATERIAL_FLAG_HAS_HEIGHT) == 0u
        || view_distance >= TERRAIN_HEIGHTS_TO.y
    {
        return vec4<f32>(terrain_axes_blend(weights, vec3<f32>(0.5)), 0.5);
    }
    var heights = vec3<f32>(0.5);
    var main_axis = select(0u, 1u, weights.y > weights.x);
    main_axis = select(main_axis, 2u, weights.z > weights[main_axis]);
    var cut = 0.0;
    for (var turn = 0u; turn < 3u; turn++) {
        let axis = (main_axis + turn) % 3u;
        if weights[axis] < 0.02 || weights[axis] * (1.0 + TERRAIN_AXIS_LIFT) <= cut {
            continue;
        }
        var direction = vec3<f32>(0.0);
        direction[axis] = select(-1.0, 1.0, n[axis] >= 0.0);
        let h = terrain_axis_height(entry, world_pos, direction, view_distance);
        heights[axis] = h;
        cut = max(cut, weights[axis] * (h + TERRAIN_AXIS_LIFT) * TERRAIN_AXIS_CUT);
    }
    let blended = terrain_axes_blend(weights, heights);
    return vec4<f32>(blended, dot(blended, heights));
}

fn terrain_parallax_uv(
    uv: vec2<f32>,
    base_grad2: f32,
    layer: i32,
    ray: vec3<f32>,
    depth: f32,
) -> vec2<f32> {
    let steepness = max(abs(ray.z), 0.12);
    let offset_uv = ray.xy / steepness * depth;
    let shift_px = length(offset_uv) / max(sqrt(base_grad2), 1e-6);
    if shift_px < 0.4 {
        return uv;
    }
    let dims = vec2<f32>(textureDimensions(t_pack_height));
    let lod = max(0.5 * log2(max(base_grad2 * dims.x * dims.y, 1.0)), 0.0);
    let steps = clamp(ceil(shift_px), 2.0, 8.0);
    let layer_depth = 1.0 / steps;
    let delta = offset_uv * layer_depth;
    var current = uv;
    var current_depth = 0.0;
    var surface_depth = 1.0 - textureSampleLevel(t_pack_height, s_material, uv, layer, lod).r;
    var prev_surface = surface_depth;
    let max_i = i32(steps);
    for (var i = 0; i < max_i && surface_depth > current_depth; i++) {
        prev_surface = surface_depth;
        current += delta;
        current_depth += layer_depth;
        surface_depth = 1.0 - textureSampleLevel(t_pack_height, s_material, current, layer, lod).r;
    }
    let after = surface_depth - current_depth;
    let before = prev_surface - (current_depth - layer_depth);
    let weight = clamp(after / min(after - before, -1e-5), 0.0, 1.0);
    return current - delta * weight;
}

fn terrain_project(
    entry: MaterialEntry,
    world_pos: vec3<f32>,
    axis: vec3<f32>,
    base_color: vec3<f32>,
    view_distance: f32,
    view: vec3<f32>,
    relief: f32,
    size: f32,
    is_primary: bool,
) -> TerrainProjection {
    if entry.model != MATERIAL_MODEL_PACK {
        return TerrainProjection(base_color, vec3<f32>(0.0, 0.0, 1.0), max(entry.roughness, 0.6), entry.metallic, 0.0, entry.reflectance, 1.0, 0.5);
    }
    let layer = i32(entry.slot);
    let tiling = pack_tiling(entry);
    var uv = source_material_uv(world_pos, axis) * tiling;
    let gradients = source_material_uv_gradients(world_pos, axis) * tiling;
    let uv_dx = gradients.xy;
    let uv_dy = gradients.zw;
    let base_grad2 = max(dot(uv_dx, uv_dx), dot(uv_dy, uv_dy));
    var copies = TerrainCopies(vec2<f32>(0.0), vec2<f32>(0.0), 0.0);
    if entry.relief.z > 0.0 {
        copies = terrain_copies(uv);
        if !is_primary {
            copies.part = select(0.0, 1.0, copies.part > 0.5);
        }
    }

    if (entry.flags & MATERIAL_FLAG_HAS_HEIGHT) != 0u && size < TERRAIN_SIZES_SEEN {
        if copies.part > 0.0 && copies.part < 1.0 {
            let h_dims = vec2<f32>(textureDimensions(t_pack_height));
            let h_lod = max(0.5 * log2(max(base_grad2 * h_dims.x * h_dims.y, 1.0)), 0.0);
            let a = textureSampleLevel(t_pack_height, s_material, uv + copies.a, layer, h_lod).r;
            let b = textureSampleLevel(t_pack_height, s_material, uv + copies.b, layer, h_lod).r;
            copies.part = terrain_copies_part(copies.part, a, b);
        }
        if is_primary {
            let fade = relief * (1.0 - smoothstep(16.8, 33.6, view_distance));
            if entry.relief.y > 0.0 && temporal.parallax_steps > 0.5 && fade > 0.0 {
                let ray = -view;
                let ray_t = vec3<f32>(source_material_uv(ray, axis), dot(ray, axis) / MATERIAL_UNIT);
                let grazing = smoothstep(0.12, 0.35, abs(ray_t.z));
                if grazing > 0.0 {
                    let start = uv + select(copies.a, copies.b, copies.part > 0.5);
                    let end = terrain_parallax_uv(start, base_grad2, layer, ray_t, entry.relief.y / MATERIAL_UNIT * tiling * fade * grazing);
                    uv += end - start;
                }
            }
        }
    }

    var picture = vec3<f32>(0.0);
    var axes = vec2<f32>(0.0);
    var total = 0.0;
    var squares = 0.0;
    let has_normal = (entry.flags & MATERIAL_FLAG_HAS_NORMAL) != 0u;
    var laid = 1.0;
    for (var index = 0; index < TERRAIN_SIZES; index++) {
        let share = terrain_size_share(index, size);
        if share > 0.0 {
            let dx = uv_dx * laid;
            let dy = uv_dy * laid;
            var at = copies;
            var spot = uv;
            if index > 0 {
                at.part = 0.0;
                at.a = vec2<f32>(0.37, 0.61) * f32(index);
                spot = uv * laid;
            }
            picture += terrain_map(0u, spot, at, dx, dy, layer).rgb * share;
            if has_normal {
                axes += (terrain_map(1u, spot, at, dx, dy, layer).ag * 2.0 - vec2<f32>(1.0)) * share;
            }
            total += share;
            squares += share * share;
        }
        laid /= TERRAIN_GROWS;
    }
    let contrast = total / sqrt(squares);
    picture /= total;
    axes *= contrast / total;
    if contrast > 1.001 {
        let mean = textureSampleLevel(t_pack_color, s_material, vec2<f32>(0.5), layer, 16.0).rgb;
        picture = max(mean + (picture - mean) * contrast, picture * 0.25);
    }
    let albedo = picture * entry.brightness;

    var tangent_normal = vec3<f32>(0.0, 0.0, 1.0);
    if has_normal {
        axes *= entry.normal_strength;
        let detail_fade = 1.0 - smoothstep(3.36, 11.2, view_distance);
        if is_primary && entry.detail_strength > 0.0 && detail_fade > 0.0 {
            let scale = max(entry.detail_tiling, 1.0);
            let detail = sample_pack_map(1u, uv * scale, uv_dx * scale, uv_dy * scale, layer);
            axes += (detail.ag * 2.0 - vec2<f32>(1.0)) * entry.detail_strength * detail_fade;
        }
        axes *= clamp(1.0 - view_distance / 2400.0, 0.0, 1.0);
        tangent_normal = normalize(vec3<f32>(axes, sqrt(max(1.0 - dot(axes, axes), 0.04))));
    }

    var roughness = entry.roughness;
    var metallic = entry.metallic;
    var occlusion = 1.0;
    if (entry.flags & MATERIAL_FLAG_HAS_SURFACE) != 0u {
        let s_dims = vec2<f32>(textureDimensions(t_pack_surface));
        let s_lod = max(0.5 * log2(max(base_grad2 * s_dims.x * s_dims.y, 1.0)), 0.0);
        let surface = sample_pack_map(2u, uv + select(copies.a, copies.b, copies.part > 0.5), uv_dx, uv_dy, layer);
        occlusion = surface.r;
        roughness = clamp(surface.g * entry.roughness, 0.03, 1.0);
        metallic = clamp(surface.b * entry.metallic, 0.0, 1.0);
    }
    let tint = mix(vec3<f32>(1.0), base_color, entry.color_influence);
    return TerrainProjection(albedo * tint, tangent_normal, roughness, metallic, 0.0, entry.reflectance, occlusion, 0.5);
}

fn terrain_world_normal(t: vec3<f32>, axis: u32, n: vec3<f32>) -> vec3<f32> {
    switch axis {
        case 0u: { return vec3<f32>(abs(t.z) * n.x, t.y + n.y, t.x + n.z); }
        case 1u: { return vec3<f32>(t.x + n.x, abs(t.z) * n.y, t.y + n.z); }
        default: { return vec3<f32>(t.x + n.x, t.y + n.y, abs(t.z) * n.z); }
    }
}

struct TerrainSurface {
    albedo: vec3<f32>,
    normal: vec3<f32>,
    roughness: f32,
    metallic: f32,
    specular: f32,
    reflectance: f32,
    occlusion: f32,
}

fn terrain_axes(normal: vec3<f32>) -> vec3<f32> {
    let n2 = normal * normal;
    let raw = n2 * n2;
    return raw / max(raw.x + raw.y + raw.z, 1e-5);
}

struct TerrainMacro {
    tone: f32,
    dry: f32,
    dry_tint: vec3<f32>,
    grow_tint: vec3<f32>,
}

fn terrain_macro(world_xz: vec2<f32>) -> TerrainMacro {
    let broad = value_noise(world_xz / 118.0 + vec2<f32>(3.7, 11.9));
    let swell = value_noise(world_xz / 26.88 + vec2<f32>(7.1, 3.3));
    let grain = value_noise(world_xz / 6.44 + vec2<f32>(19.9, 41.2));
    let dry = saturate(broad * 0.65 + swell * 0.45 + grain * 0.2 - 0.15);
    return TerrainMacro(
        0.8 + 0.2 * broad + 0.14 * swell + 0.08 * grain,
        dry,
        mix(vec3<f32>(1.0), vec3<f32>(1.05, 1.0, 0.92), dry),
        mix(vec3<f32>(0.86, 0.88, 1.1), vec3<f32>(1.5, 1.0, 1.3), dry),
    );
}

const TERRAIN_AXIS_LIFT: f32 = 0.25;
const TERRAIN_AXIS_CUT: f32 = 0.35;

fn terrain_axes_blend(weights: vec3<f32>, heights: vec3<f32>) -> vec3<f32> {
    var blended = weights * (heights + vec3<f32>(TERRAIN_AXIS_LIFT));
    let peak = max(blended.x, max(blended.y, blended.z));
    blended = max(blended - vec3<f32>(peak * TERRAIN_AXIS_CUT), vec3<f32>(0.0));
    return blended / max(blended.x + blended.y + blended.z, 1e-5);
}

fn terrain_surface(
    entry: MaterialEntry,
    world_pos: vec3<f32>,
    geometric_normal: vec3<f32>,
    base_color: vec3<f32>,
    view_distance: f32,
    view: vec3<f32>,
    parallax: f32,
    blended: vec3<f32>,
    macro_tone: TerrainMacro,
    allow_parallax: bool,
) -> TerrainSurface {
    let n = geometric_normal;
    let size = terrain_size(entry, view_distance);
    var albedo = vec3<f32>(0.0);
    var normal = vec3<f32>(0.0);
    var roughness = 0.0;
    var metallic = 0.0;
    var specular = 0.0;
    var reflectance = 0.0;
    var occlusion = 0.0;
    let axis_limit = select(3u, 0u, camera.camera_pos.w < 0.0);
    for (var axis = 0u; axis < axis_limit; axis++) {
        let w = blended[axis];
        if w <= 0.001 {
            continue;
        }
        var direction = vec3<f32>(0.0);
        direction[axis] = select(-1.0, 1.0, n[axis] >= 0.0);
        let relief = smoothstep(0.82, 0.97, abs(n[axis])) * parallax;
        let p = terrain_project(
            entry,
            world_pos,
            direction,
            base_color,
            view_distance,
            view,
            relief,
            size,
            allow_parallax,
        );
        albedo += p.albedo * w;
        normal += terrain_world_normal(p.tangent_normal, axis, n) * w;
        roughness += p.roughness * w;
        metallic += p.metallic * w;
        specular += p.specular * w;
        reflectance += p.reflectance * w;
        occlusion += p.occlusion * w;
    }

    let growing = saturate((albedo.g - max(albedo.r, albedo.b)) / max(albedo.g, 1e-4) * 4.0);
    albedo *= macro_tone.tone;
    albedo *= macro_tone.dry_tint;
    albedo *= mix(vec3<f32>(1.0), macro_tone.grow_tint, growing);
    specular -= 0.3 * max(growing, smoothstep(0.55, 0.9, roughness) * 0.85);

    return TerrainSurface(
        albedo,
        normalize(normal),
        clamp(roughness, 0.03, 1.0),
        metallic,
        specular,
        reflectance,
        occlusion,
    );
}
