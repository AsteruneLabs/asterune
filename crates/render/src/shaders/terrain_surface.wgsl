struct TerrainVertOut {
    @builtin(position) @invariant clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) @interpolate(flat) materials: vec4<u32>,
    @location(3) weights: vec4<f32>,
    @location(4) view_depth: f32,
    @location(5) current_clip: vec4<f32>,
    @location(6) previous_clip: vec4<f32>,
    @location(7) traits: vec2<f32>,
    @location(8) ground: vec3<f32>,
}

@vertex
fn vs_terrain(in: TerrainVertIn) -> TerrainVertOut {
    var out: TerrainVertOut;
    let place = terrain_place(in);
    let morph = terrain_morph(place, terrain_look.eye.xyz, in.morph);
    let previous_morph = terrain_morph(place, terrain_look.previous_eye.xyz, in.morph);
    let world = vec4<f32>(terrain_moved(in, place, morph), 1.0);
    out.clip_pos = camera.view_proj * world;
    out.current_clip = temporal.unjittered_view_proj * world;
    out.previous_clip = temporal.previous_view_proj
        * vec4<f32>(terrain_moved(in, place, previous_morph), 1.0);
    out.view_depth = out.clip_pos.w;
    out.world_pos = world.xyz;
    out.world_normal = terrain_faces(in, morph);
    out.materials = in.materials;
    out.weights = terrain_shares(in, morph);
    out.traits = mix(in.traits.xy, in.traits.zw, morph);
    out.ground = world.xyz;
    return out;
}

struct TerrainPatchIn {
    @location(0) grid: vec4<u32>,
    @location(1) a: vec3<f32>,
    @location(2) b: vec3<f32>,
    @location(3) c: vec3<f32>,
    @location(4) normals: vec3<u32>,
    @location(5) shares: vec3<u32>,
    @location(6) traits: vec3<u32>,
    @location(7) materials: vec2<u32>,
}

fn terrain_patch_weights(grid: vec3<u32>, edges: u32) -> vec3<f32> {
    let steps = grid.z;
    var part = vec3<u32>(steps - grid.x - grid.y, grid.x, grid.y);
    if part.z == 0u {
        let step_ = steps >> (edges & 255u);
        part.y = part.y / step_ * step_;
        part.x = steps - part.y;
    } else if part.x == 0u {
        let step_ = steps >> ((edges >> 8u) & 255u);
        part.z = part.z / step_ * step_;
        part.y = steps - part.z;
    } else if part.y == 0u {
        let step_ = steps >> ((edges >> 16u) & 255u);
        part.x = part.x / step_ * step_;
        part.z = steps - part.x;
    }
    return vec3<f32>(part) / f32(steps);
}

fn terrain_height_of(entry: MaterialEntry, place: vec3<f32>, normal: vec3<f32>, side: f32) -> f32 {
    let layer = i32(entry.slot);
    let tiling = pack_tiling(entry);
    let texels = f32(textureDimensions(t_pack_height).x);
    let lod = log2(max(side / MATERIAL_UNIT * tiling * texels * 0.5, 1.0));
    let weights = terrain_axes(normal);
    var heights = vec3<f32>(0.0);
    for (var axis = 0u; axis < 3u; axis++) {
        if weights[axis] < 0.02 {
            continue;
        }
        var direction = vec3<f32>(0.0);
        direction[axis] = select(-1.0, 1.0, normal[axis] >= 0.0);
        let uv = source_material_uv(place, direction) * tiling;
        var copies = TerrainCopies(vec2<f32>(0.0), vec2<f32>(0.0), 0.0);
        if entry.relief.z > 0.0 {
            copies = terrain_copies(uv);
        }
        if copies.part <= 0.0 {
            heights[axis] = textureSampleLevel(t_pack_height, s_material, uv + copies.a, layer, lod).r;
        } else if copies.part >= 1.0 {
            heights[axis] = textureSampleLevel(t_pack_height, s_material, uv + copies.b, layer, lod).r;
        } else {
            let a = textureSampleLevel(t_pack_height, s_material, uv + copies.a, layer, lod).r;
            let b = textureSampleLevel(t_pack_height, s_material, uv + copies.b, layer, lod).r;
            heights[axis] = mix(a, b, terrain_copies_part(copies.part, a, b));
        }
    }
    return dot(terrain_axes_blend(weights, heights), heights);
}

const TERRAIN_PATCHES: f32 = 0.8;
const TERRAIN_PATCHES_TO: vec2<f32> = vec2<f32>(180.0, 420.0);

fn terrain_patches(shares: vec4<f32>, materials: vec4<u32>, place: vec2<f32>, view_distance: f32) -> vec4<f32> {
    let mixed = shares * (vec4<f32>(1.0) - shares) * 4.0;
    let strength = TERRAIN_PATCHES * (1.0 - smoothstep(TERRAIN_PATCHES_TO.x, TERRAIN_PATCHES_TO.y, view_distance));
    if strength <= 0.0 || max(max(mixed.x, mixed.y), max(mixed.z, mixed.w)) <= 0.05 {
        return shares;
    }
    var patched = shares;
    for (var i = 0u; i < 4u; i++) {
        if mixed[i] <= 0.0 || materials[i] == TERRAIN_NO_MATERIAL {
            continue;
        }
        let own = f32(materials[i]) * vec2<f32>(7.31, 3.17);
        let noise = value_noise(place * 0.85 + own) + 0.6 * value_noise(place * 2.3 - own) - 0.8;
        patched[i] = max(shares[i] + noise * mixed[i] * strength, 0.0);
    }
    return patched;
}

fn terrain_raise(place: vec3<f32>, normal: vec3<f32>, materials: vec4<u32>, laid: vec4<f32>) -> f32 {
    let away = distance(place, terrain_look.eye.xyz);
    let share = terrain_relief_share(away);
    if share <= 0.0 {
        return 0.0;
    }
    let side = terrain_relief_side(away);
    let shares = terrain_patches(laid, materials, place.xz, away);
    var raised = vec4<f32>(0.0);
    var levels = vec4<f32>(-1.0);
    for (var i = 0u; i < 4u; i++) {
        if shares[i] <= 0.04 || materials[i] == TERRAIN_NO_MATERIAL {
            continue;
        }
        let entry = material_entry(terrain_word(materials[i]));
        var height = 0.5;
        if entry.model == MATERIAL_MODEL_PACK && (entry.flags & MATERIAL_FLAG_HAS_HEIGHT) != 0u && entry.relief.y > 0.0 {
            height = terrain_height_of(entry, place, normal, side);
        }
        levels[i] = terrain_material_level(shares[i], height);
        raised[i] = (height - 0.5) * terrain_look.depths[materials[i] / 4u][materials[i] % 4u];
    }
    let peak = max(max(levels.x, levels.y), max(levels.z, levels.w));
    let blend = max(levels - vec4<f32>(peak - TERRAIN_BLEND_DEPTH), vec4<f32>(0.0));
    return dot(blend, raised) / max(dot(blend, vec4<f32>(1.0)), 1e-5) * share;
}

@vertex
fn vs_terrain_relief(in: TerrainPatchIn) -> TerrainVertOut {
    let part = terrain_patch_weights(in.grid.xyz, in.materials.y);
    let origin = terrain_relief_origin();
    let place = origin + (in.a * part.x + in.b * part.y + in.c * part.z);
    let normal = normalize(
        terrain_normal(unpack2x16snorm(in.normals.x)) * part.x
            + terrain_normal(unpack2x16snorm(in.normals.y)) * part.y
            + terrain_normal(unpack2x16snorm(in.normals.z)) * part.z,
    );
    let shares = unpack4x8unorm(in.shares.x) * part.x
        + unpack4x8unorm(in.shares.y) * part.y
        + unpack4x8unorm(in.shares.z) * part.z;
    let materials = unpack4xU8(in.materials.x);
    let world = vec4<f32>(place + normal * terrain_raise(place, normal, materials, shares), 1.0);
    var out: TerrainVertOut;
    out.clip_pos = camera.view_proj * world;
    out.current_clip = temporal.unjittered_view_proj * world;
    out.previous_clip = temporal.previous_view_proj * world;
    out.view_depth = out.clip_pos.w;
    out.world_pos = world.xyz;
    out.world_normal = normal;
    out.materials = materials;
    out.weights = shares;
    out.traits = unpack2x16unorm(in.traits.x) * part.x
        + unpack2x16unorm(in.traits.y) * part.y
        + unpack2x16unorm(in.traits.z) * part.z;
    out.ground = place;
    return out;
}

const TERRAIN_NO_MATERIAL: u32 = 255u;
const TERRAIN_BLEND_DEPTH: f32 = 0.22;
const TERRAIN_BLEND_HEIGHT: f32 = 0.45;

fn terrain_material_level(weight: f32, height: f32) -> f32 {
    return mix(-1.0, weight + height * TERRAIN_BLEND_HEIGHT, smoothstep(0.04, 0.13, weight));
}

fn terrain_word(index: u32) -> u32 {
    let row = terrain_look.words[(index & 255u) / 4u];
    return row[index % 4u];
}

fn terrain_tint(index: u32) -> vec3<f32> {
    return terrain_look.colors[index & 255u].rgb;
}

fn terrain_surface_of(
    index: u32,
    world_pos: vec3<f32>,
    normal: vec3<f32>,
    view_distance: f32,
    view: vec3<f32>,
    axis_blend: vec3<f32>,
    macro_tone: TerrainMacro,
    allow_parallax: bool,
) -> TerrainSurface {
    let word = terrain_word(index);
    let entry = material_entry(word);
    var surface = terrain_surface(
        entry,
        world_pos,
        normal,
        terrain_tint(index),
        view_distance,
        view,
        1.0 - terrain_relief_share(view_distance),
        axis_blend,
        macro_tone,
        allow_parallax,
    );
    surface.albedo *= terrain_look.colors[index & 255u].a;
    return surface;
}

fn terrain_weathered(albedo: vec3<f32>, wet: f32, sediment: f32) -> vec3<f32> {
    let grey = dot(albedo, vec3<f32>(0.2126, 0.7152, 0.0722));
    let dust = mix(albedo, grey * vec3<f32>(1.18, 1.04, 0.84), 0.3) * 1.08;
    return mix(albedo, dust, sediment * 0.6) * (1.0 - 0.3 * wet);
}

fn terrain_band(value: f32, width: f32) -> f32 {
    let pixel = max(fwidth(value), 1e-5);
    return 1.0 - smoothstep(width * 0.5, width * 0.5 + pixel * 1.25, abs(value));
}

fn terrain_brush_reach(world_pos: vec3<f32>) -> f32 {
    let local = world_pos - terrain_look.brush_center.xyz;
    let radius = max(terrain_look.brush_center.w, 0.01);
    let yaw = terrain_look.brush_extra.x;
    let turned = vec3<f32>(
        local.x * cos(yaw) - local.z * sin(yaw),
        local.y,
        local.x * sin(yaw) + local.z * cos(yaw),
    );
    let shape = u32(terrain_look.brush_shape.x + 0.5);
    if shape == 1u {
        return max(max(abs(turned.x), abs(turned.y)), abs(turned.z)) / radius;
    }
    if shape == 2u {
        return max(length(turned.xz) / radius, abs(turned.y) / max(terrain_look.brush_shape.z, 0.01));
    }
    return length(turned) / radius;
}

fn terrain_overlay(world_pos: vec3<f32>, normal: vec3<f32>) -> vec4<f32> {
    var overlay = vec4<f32>(0.0);
    let time = terrain_look.params.x;
    if terrain_look.brush_color.a > 0.0 {
        let reach = terrain_brush_reach(world_pos);
        let color = terrain_look.brush_color.rgb;
        let strength = terrain_look.brush_color.a;
        let falloff = clamp(terrain_look.brush_shape.y, 0.0, 1.0);
        let inside = 1.0 - smoothstep(0.98, 1.0, reach);
        let core = 1.0 - falloff;
        let weight = select(
            1.0 - smoothstep(core, 1.0, reach),
            select(0.0, 1.0, reach <= 1.0),
            falloff < 0.01,
        );
        var alpha = inside * (0.07 + 0.16 * weight * terrain_look.brush_shape.w);
        let rim = terrain_band(reach - 1.0, 0.022);
        alpha = max(alpha, rim * 0.95);
        if falloff > 0.02 && falloff < 0.98 {
            let dash = step(0.5, fract(atan2(world_pos.z - terrain_look.brush_center.z, world_pos.x - terrain_look.brush_center.x) * 7.6394 + time * 0.25));
            alpha = max(alpha, terrain_band(reach - core, 0.012) * 0.55 * dash);
        }
        let local = world_pos.xz - terrain_look.brush_center.xz;
        let tick = max(terrain_look.brush_center.w * 0.12, 0.6);
        let crosshair = max(
            terrain_band(local.x, 0.08) * step(abs(local.y), tick),
            terrain_band(local.y, 0.08) * step(abs(local.x), tick),
        );
        alpha = max(alpha, crosshair * 0.9);
        if terrain_look.params.y > 0.5 {
            let cells = world_pos;
            let lines = max(max(terrain_band(fract(cells.x + 0.5) - 0.5, 0.02), terrain_band(fract(cells.z + 0.5) - 0.5, 0.02)),
                terrain_band(fract(cells.y + 0.5) - 0.5, 0.02) * (1.0 - abs(normal.y)));
            alpha = max(alpha, lines * 0.22 * inside * (1.0 - reach * 0.7));
        }
        overlay = vec4<f32>(color * alpha, alpha) * min(strength * 4.0, 1.0);
    }
    if terrain_look.region_min.w > 0.0 {
        let low = terrain_look.region_min.xyz;
        let high = terrain_look.region_max.xyz;
        let inside = select(
            0.0,
            1.0,
            all(world_pos >= low - vec3<f32>(0.0028)) && all(world_pos <= high + vec3<f32>(0.0028)),
        );
        let color = terrain_look.region_color.rgb;
        let below = world_pos - low;
        let above = high - world_pos;
        let edge = max(
            terrain_band(min(below.x, above.x), 0.35) * (1.0 - abs(normal.x)),
            terrain_band(min(below.z, above.z), 0.35) * (1.0 - abs(normal.z)),
        );
        let pulse = 0.5 + 0.5 * sin(time * 3.0);
        let alpha = max(0.10 + 0.04 * pulse, edge * 0.9) * terrain_look.region_color.a * inside;
        let mark = vec4<f32>(color * alpha, alpha);
        overlay = mark + overlay * (1.0 - mark.a);
    }
    return overlay;
}

@fragment
fn fs_terrain(in: TerrainVertOut) -> FragmentOut {
    return shade_terrain(in);
}

@fragment
fn fs_terrain_probe_bake(in: TerrainVertOut) -> FragmentOut {
    if dot(in.world_normal, camera.camera_pos.xyz - in.world_pos) < 0.0 {
        var inside: FragmentOut;
        inside.color = vec4<f32>(0.0, 0.0, 0.0, -1.0);
        return inside;
    }
    return shade_terrain(in);
}

fn shade_terrain(in: TerrainVertOut) -> FragmentOut {
    let geometric = normalize(in.world_normal);
    let to_eye = camera.camera_pos.xyz - in.world_pos;
    let view_distance = length(to_eye);
    let view = to_eye / max(view_distance, 1e-4);
    var ids = in.materials;
    var weights = terrain_patches(in.weights, in.materials, in.ground.xz, view_distance);
    for (var round = 0u; round < 3u; round++) {
        for (var i = 0u; i < 3u - round; i++) {
            let heavier = weights[i + 1u] > weights[i];
            if heavier {
                let w = weights[i];
                weights[i] = weights[i + 1u];
                weights[i + 1u] = w;
                let id = ids[i];
                ids[i] = ids[i + 1u];
                ids[i + 1u] = id;
            }
        }
    }
    let macro_tone = terrain_macro(in.ground.xz);
    let base_axes = terrain_base_axes(geometric, view_distance);
    var count = 1u;
    var axis_blends: array<vec3<f32>, 4>;
    var blend = vec4<f32>(1.0, 0.0, 0.0, 0.0);
    let single_material = weights[1] <= 0.04
        || ids[1] == TERRAIN_NO_MATERIAL
        || (weights[0] >= 0.13 && weights[1] + TERRAIN_BLEND_HEIGHT <= weights[0] - TERRAIN_BLEND_DEPTH);
    if single_material {
        let dominant_axis = max(base_axes.x, max(base_axes.y, base_axes.z));
        if dominant_axis >= 0.98 {
            axis_blends[0] = base_axes;
        } else {
            let entry0 = material_entry(terrain_word(ids[0]));
            axis_blends[0] = terrain_material_axes_height(entry0, in.ground, geometric, base_axes, view_distance).xyz;
        }
    } else {
        count = 4u;
        blend = vec4<f32>(0.0);
        var peak = -1.0;
        let mat_limit = select(4u, 0u, camera.camera_pos.w < 0.0);
        for (var i = 0u; i < mat_limit; i++) {
            if i >= count {
                break;
            }
            if i > 0u && (weights[i] <= 0.04 || ids[i] == TERRAIN_NO_MATERIAL
                || weights[i] + TERRAIN_BLEND_HEIGHT <= peak - TERRAIN_BLEND_DEPTH) {
                count = i;
                break;
            }
            let entry = material_entry(terrain_word(ids[i]));
            let hb = terrain_material_axes_height(entry, in.ground, geometric, base_axes, view_distance);
            axis_blends[i] = hb.xyz;
            let level = terrain_material_level(weights[i], hb.w);
            blend[i] = level;
            peak = max(peak, level);
        }
        var total = 0.0;
        for (var i = 0u; i < count; i++) {
            blend[i] = max(blend[i] - (peak - TERRAIN_BLEND_DEPTH), 0.0);
            total += blend[i];
        }
        blend /= max(total, 1e-5);
        var kept_total = 0.0;
        for (var i = 0u; i < count; i++) {
            if blend[i] < 0.02 {
                blend[i] = 0.0;
            }
            kept_total += blend[i];
        }
        blend /= max(kept_total, 1e-5);
    }

    var albedo = vec3<f32>(0.0);
    var normal = vec3<f32>(0.0);
    var surface = material_plain();
    surface.roughness = 0.0;
    surface.specular = 0.0;
    surface.occlusion = 0.0;
    var emission = 0.0;
    let shade_limit = min(count, select(4u, 0u, camera.camera_pos.w < 0.0));
    for (var i = 0u; i < shade_limit; i++) {
        let w = blend[i];
        if w <= 0.001 {
            continue;
        }
        let s = terrain_surface_of(ids[i], in.ground, geometric, view_distance, view, axis_blends[i], macro_tone, i == 0u);
        albedo += s.albedo * w;
        normal += s.normal * w;
        surface.roughness += s.roughness * w;
        surface.metallic += s.metallic * w;
        surface.specular += s.specular * w;
        surface.reflectance += s.reflectance * w;
        surface.occlusion += s.occlusion * w;
        emission += material_entry(terrain_word(ids[i])).emission * w;
    }
    let wet = smoothstep(0.35, 0.9, in.traits.x);
    albedo = terrain_weathered(albedo, wet, in.traits.y);
    surface.roughness *= 1.0 - 0.25 * wet;
    surface.albedo = vec3<f32>(1.0);
    surface.emission = emission;
    let dominant = terrain_word(ids[0]);
    let material = material_entry(dominant);

    var shaded: VertOut;
    shaded.clip_pos = in.clip_pos;
    shaded.world_normal = geometric;
    shaded.uv = vec2<f32>(0.0);
    shaded.world_pos = in.world_pos;
    shaded.face_uv = vec4<f32>(0.5, 0.5, 0.0, 0.0);
    shaded.object_pos = in.world_pos;
    shaded.object_normal = geometric;
    shaded.unit_pos = vec3<f32>(0.0);
    shaded.base_color = vec4<f32>(1.0);
    shaded.part_params = vec4<f32>(1.0, 1.0, 0.0, 0.0);
    shaded.part_meta = vec4<u32>(0u, 0u, dominant, 0u);
    shaded.view_depth = in.view_depth;
    shaded.current_clip = in.current_clip;
    shaded.previous_clip = in.previous_clip;
    shaded.object_up = vec3<f32>(0.0, 1.0, 0.0);

    var out = light_fragment(
        shaded,
        vec4<f32>(albedo, 1.0),
        normalize(normal),
        surface,
        material,
        dominant & 0xffu,
        vec3<f32>(1.0),
        0.0,
        0.0,
    );
    if terrain_look.brush_color.a > 0.0 || terrain_look.region_min.w > 0.0 {
        let overlay = terrain_overlay(in.world_pos, geometric);
        if overlay.a > 0.0 {
            let base = out.color.rgb;
            let luma = dot(base, vec3<f32>(0.2126, 0.7152, 0.0722));
            let lift = max(luma, 0.18) * 1.7 + 0.05;
            out.color = vec4<f32>(base * (1.0 - overlay.a) + overlay.rgb * lift, out.color.a);
        }
    }
    return out;
}
