@group(3) @binding(0) var rt_scene: acceleration_structure;
@group(3) @binding(6) var rt_moving: acceleration_structure;
@group(3) @binding(1) var<storage, read> rt_vertices: array<f32>;
@group(3) @binding(2) var<storage, read> rt_indices: array<u32>;
@group(3) @binding(3) var<storage, read> rt_instances: array<RtInstance>;
@group(3) @binding(4) var rt_textures: texture_2d_array<f32>;
@group(3) @binding(5) var rt_sampler: sampler;
@group(3) @binding(7) var<uniform> rt_terrain: RtTerrain;

struct RtTerrain {
    words: array<vec4<u32>, 64>,
    colors: array<vec4<f32>, 256>,
}

// Must match `RtInstance` in `render/ray_tracing.rs`.
struct RtInstance {
    base_color: vec4<f32>,
    part_params: vec4<f32>,
    part_meta: vec4<u32>,
    geometry: vec4<u32>,
}

const RT_GEOMETRY_TERRAIN: u32 = 1u;
const RT_SURFACE_EMISSIVE: u32 = 8u;
const RT_SURFACE_APPEARANCE: u32 = 16u;
const RT_SURFACE_EMISSIVE_COLOR: u32 = 32u;
const RT_SURFACE_EMISSIVE_MISSING: u32 = 67108864u;
const RT_HAS_TERRAIN: bool = true;

const RT_VERTEX_FLOATS: u32 = 12u;
const RT_MASK_ALL: u32 = 0xffu;
const RT_MASK_WORLD: u32 = 1u;

struct RtHit {
    hit: bool,
    t: f32,
    position: vec3<f32>,
    normal: vec3<f32>,
    object_pos: vec3<f32>,
    object_normal: vec3<f32>,
    uv: vec2<f32>,
    instance: u32,
    back: bool,
    corners: vec3<u32>,
    barycentric: vec3<f32>,
}

fn rt_vertex(index: u32, offset: u32) -> vec3<f32> {
    let base = index * RT_VERTEX_FLOATS + offset;
    return vec3<f32>(rt_vertices[base], rt_vertices[base + 1u], rt_vertices[base + 2u]);
}

fn rt_vertex_uv(index: u32) -> vec2<f32> {
    let base = index * RT_VERTEX_FLOATS + 6u;
    return vec2<f32>(rt_vertices[base], rt_vertices[base + 1u]);
}

fn rt_miss() -> RtHit {
    return RtHit(false, 0.0, vec3<f32>(0.0), vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0), vec3<f32>(0.0, 1.0, 0.0), vec2<f32>(0.0), 0u, false, vec3<u32>(0u), vec3<f32>(0.0));
}

fn rt_nearest(origin: vec3<f32>, direction: vec3<f32>, t_min: f32, t_max: f32, mask: u32, flags: u32) -> RayIntersection {
    var still: ray_query;
    rayQueryInitialize(&still, rt_scene, RayDesc(RAY_FLAG_FORCE_OPAQUE | flags, mask, t_min, t_max, origin, direction));
    while rayQueryProceed(&still) {}
    let first = rayQueryGetCommittedIntersection(&still);
    var reach = t_max;
    if first.kind != RAY_QUERY_INTERSECTION_NONE {
        if (flags & RAY_FLAG_TERMINATE_ON_FIRST_HIT) != 0u {
            return first;
        }
        reach = first.t;
    }
    var moving: ray_query;
    rayQueryInitialize(&moving, rt_moving, RayDesc(RAY_FLAG_FORCE_OPAQUE | flags, mask, t_min, reach, origin, direction));
    while rayQueryProceed(&moving) {}
    let second = rayQueryGetCommittedIntersection(&moving);
    if second.kind != RAY_QUERY_INTERSECTION_NONE {
        return second;
    }
    return first;
}

fn rt_hit(found: RayIntersection, origin: vec3<f32>, direction: vec3<f32>) -> RtHit {
    if found.kind == RAY_QUERY_INTERSECTION_NONE {
        return rt_miss();
    }
    let record = rt_instances[found.instance_custom_data];
    let first = record.geometry.y + found.primitive_index * 3u;
    let i0 = rt_indices[first] + record.geometry.x;
    let i1 = rt_indices[first + 1u] + record.geometry.x;
    let i2 = rt_indices[first + 2u] + record.geometry.x;
    let w = vec3<f32>(1.0 - found.barycentrics.x - found.barycentrics.y, found.barycentrics);
    let p0 = rt_vertex(i0, 0u);
    let p1 = rt_vertex(i1, 0u);
    let p2 = rt_vertex(i2, 0u);
    let local = p0 * w.x + p1 * w.y + p2 * w.z;
    var local_normal = rt_vertex(i0, 3u) * w.x + rt_vertex(i1, 3u) * w.y + rt_vertex(i2, 3u) * w.z;
    let face = cross(p1 - p0, p2 - p0);
    if dot(local_normal, local_normal) < 1e-12 {
        local_normal = face;
    }
    local_normal = normalize(local_normal);
    let m = found.object_to_world;
    let scale = vec3<f32>(length(m[0]), length(m[1]), length(m[2]));
    let inverse_square = 1.0 / max(scale * scale, vec3<f32>(1e-12));
    var normal = normalize(m[0] * (local_normal.x * inverse_square.x)
        + m[1] * (local_normal.y * inverse_square.y)
        + m[2] * (local_normal.z * inverse_square.z));
    let geometric = m[0] * (face.x * inverse_square.x)
        + m[1] * (face.y * inverse_square.y)
        + m[2] * (face.z * inverse_square.z);
    let back = dot(geometric, direction) > 0.0;
    if back {
        normal = -normal;
    }
    if dot(normal, direction) > 0.0 {
        normal = normalize(normal - direction * (dot(normal, direction) + 1e-3));
    }
    var hit: RtHit;
    hit.hit = true;
    hit.t = found.t;
    hit.position = origin + direction * found.t;
    hit.normal = normal;
    hit.object_pos = local * scale;
    hit.object_normal = local_normal;
    hit.uv = (rt_vertex_uv(i0) * w.x + rt_vertex_uv(i1) * w.y + rt_vertex_uv(i2) * w.z) * record.part_params.xy;
    hit.instance = found.instance_custom_data;
    hit.back = back;
    hit.corners = vec3<u32>(i0, i1, i2);
    hit.barycentric = w;
    return hit;
}

fn rt_emissive_mask(record: RtInstance, uv: vec2<f32>) -> vec3<f32> {
    let maps = record.part_meta.x >> 1u;
    if !world_has(OFF_SURFACE_MAPS) || (maps & RT_SURFACE_APPEARANCE) == 0u {
        return vec3<f32>(1.0);
    }
    if (maps & (RT_SURFACE_EMISSIVE_COLOR | RT_SURFACE_EMISSIVE)) != 0u {
        let layer = record.geometry.w >> 1u;
        if layer == 0u {
            return vec3<f32>(0.0);
        }
        let texel = textureSampleLevel(rt_textures, rt_sampler, uv, i32(layer - 1u), 0.0);
        return select(vec3<f32>(texel.a), texel.rgb, (maps & RT_SURFACE_EMISSIVE_COLOR) != 0u);
    }
    if (maps & RT_SURFACE_EMISSIVE_MISSING) != 0u {
        return vec3<f32>(0.0);
    }
    return vec3<f32>(1.0);
}

struct RtSurface {
    albedo: vec3<f32>,
    emission: vec3<f32>,
    roughness: f32,
    metallic: f32,
    reflectance: f32,
}

fn rt_surface(hit: RtHit, footprint: f32) -> RtSurface {
    let record = rt_instances[hit.instance];
    if RT_HAS_TERRAIN && record.geometry.w == RT_GEOMETRY_TERRAIN {
        return rt_terrain_surface(hit, footprint);
    }
    var albedo = record.base_color.rgb;
    let packed = record.part_meta.z;
    let material = material_entry(packed);
    var surface = material_plain();
    let style = record.part_meta.y;
    let textured = (record.part_meta.x & 1u) != 0u && record.geometry.z > 0u;
    if textured && style != 2u && style != 7u {
        let texel = textureSampleLevel(rt_textures, rt_sampler, hit.uv, i32(record.geometry.z - 1u), 0.0);
        albedo *= texel.rgb;
    } else if material.model == MATERIAL_MODEL_PACK && world_has(OFF_PACK_MATERIALS) {
        let tiling = pack_tiling(material);
        let uv = source_material_uv(hit.object_pos, hit.object_normal) * tiling;
        let width = footprint / MATERIAL_UNIT * tiling;
        let layer = i32(material.slot);
        let picture = sample_pack_map(0u, uv, vec2<f32>(width, 0.0), vec2<f32>(0.0, width), layer);
        let influence = material.color_influence;
        var part_color = albedo;
        if material.picture_mean.w > 0.0 {
            let reference = mix(vec3<f32>(material.picture_mean.w), material.picture_mean.rgb, influence);
            part_color /= max(reference, vec3<f32>(0.02));
        }
        let tint = mix(vec3<f32>(1.0), part_color, influence);
        albedo = min(picture.rgb * material.brightness * tint, vec3<f32>(1.0));
        surface.roughness = material.roughness;
        surface.metallic = material.metallic;
        if (material.flags & MATERIAL_FLAG_HAS_SURFACE) != 0u {
            let maps = sample_pack_map(2u, uv, vec2<f32>(width, 0.0), vec2<f32>(0.0, width), layer);
            surface.roughness = clamp(maps.g * material.roughness, 0.03, 1.0);
            surface.metallic = clamp(maps.b * material.metallic, 0.0, 1.0);
        }
        surface.reflectance = material.reflectance;
        surface.emission = material.emission;
    } else {
        surface = material_entry_surface(material);
    }
    if material.overrides.x >= 0.0 {
        surface.roughness = clamp(material.overrides.x, 0.03, 1.0);
    }
    if material.overrides.y >= 0.0 {
        surface.metallic = clamp(material.overrides.y, 0.0, 1.0);
    }
    albedo *= material.tint.rgb;
    let reflectance = clamp(max(surface.reflectance, record.part_params.z), 0.0, 1.0);
    return RtSurface(
        albedo,
        albedo * surface.emission + material.emissive.rgb * rt_emissive_mask(record, hit.uv),
        surface.roughness,
        surface.metallic,
        reflectance,
    );
}

const RT_TERRAIN_NO_MATERIAL: u32 = 255u;

fn rt_terrain_material(id: u32, hit: RtHit, footprint: f32) -> vec4<f32> {
    let index = id & 255u;
    let word = rt_terrain.words[index / 4u][index % 4u];
    let look = rt_terrain.colors[index];
    let material = material_entry(word);
    var albedo = look.rgb;
    var roughness = max(material.roughness, 0.6);
    if material.model == MATERIAL_MODEL_PACK && world_has(OFF_PACK_MATERIALS) {
        let tiling = pack_tiling(material);
        let uv = source_material_uv(hit.position, hit.normal) * tiling;
        let width = footprint / MATERIAL_UNIT * tiling;
        let layer = i32(material.slot);
        let picture = sample_pack_map(0u, uv, vec2<f32>(width, 0.0), vec2<f32>(0.0, width), layer);
        albedo = picture.rgb * material.brightness * mix(vec3<f32>(1.0), look.rgb, material.color_influence);
        roughness = material.roughness;
        if (material.flags & MATERIAL_FLAG_HAS_SURFACE) != 0u {
            let maps = sample_pack_map(2u, uv, vec2<f32>(width, 0.0), vec2<f32>(0.0, width), layer);
            roughness = maps.g * material.roughness;
        }
    }
    return vec4<f32>(min(albedo * look.a, vec3<f32>(1.0)), clamp(roughness, 0.03, 1.0));
}

fn rt_terrain_surface(hit: RtHit, footprint: f32) -> RtSurface {
    var ids = array<u32, 9>();
    var amounts = array<f32, 9>();
    var count = 0u;
    for (var corner = 0u; corner < 3u; corner++) {
        let base = hit.corners[corner] * RT_VERTEX_FLOATS + 6u;
        let packed_ids = u32(rt_vertices[base]);
        let packed_amounts = u32(rt_vertices[base + 1u]);
        for (var slot = 0u; slot < 3u; slot++) {
            let id = (packed_ids >> (slot * 8u)) & 255u;
            let amount = f32((packed_amounts >> (slot * 8u)) & 255u) / 255.0 * hit.barycentric[corner];
            if id == RT_TERRAIN_NO_MATERIAL || amount <= 0.0 {
                continue;
            }
            var found = false;
            for (var i = 0u; i < count; i++) {
                if ids[i] == id {
                    amounts[i] += amount;
                    found = true;
                    break;
                }
            }
            if !found {
                ids[count] = id;
                amounts[count] = amount;
                count += 1u;
            }
        }
    }
    var albedo = vec3<f32>(0.0);
    var roughness = 0.0;
    var total = 0.0;
    for (var drawn = 0u; drawn < 3u; drawn++) {
        var heaviest = 0u;
        var weight = 0.0;
        for (var i = 0u; i < count; i++) {
            if amounts[i] > weight {
                weight = amounts[i];
                heaviest = i;
            }
        }
        if weight <= 0.0 || (drawn > 0u && weight < 0.08) {
            break;
        }
        amounts[heaviest] = 0.0;
        let material = rt_terrain_material(ids[heaviest], hit, footprint);
        albedo += material.rgb * weight;
        roughness += material.a * weight;
        total += weight;
    }
    if total <= 0.0 {
        return RtSurface(vec3<f32>(0.5), vec3<f32>(0.0), 1.0, 0.0, 0.0);
    }
    return RtSurface(albedo / total, vec3<f32>(0.0), roughness / total, 0.0, 0.0);
}

struct RtShadowRay {
    light: vec3<f32>,
    origin: vec3<f32>,
    toward: vec3<f32>,
    reach: f32,
}

fn rt_no_shadow_ray() -> RtShadowRay {
    return RtShadowRay(vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0, 1.0, 0.0), 0.0);
}

fn rt_lamp(index: u32, position: vec3<f32>, normal: vec3<f32>, lift: vec3<f32>) -> vec3<f32> {
    let light = diffuse_lamp(index, position, normal).light;
    if max3(light) <= 1e-5 {
        return vec3<f32>(0.0);
    }
    return light * lamp_visibility_fast(index, position + lift);
}

struct RtDirect {
    known: vec3<f32>,
    shadow: RtShadowRay,
}

fn rt_direct(position: vec3<f32>, normal: vec3<f32>, lift: vec3<f32>) -> RtDirect {
    var known = vec3<f32>(0.0);
    var shadow = rt_no_shadow_ray();
    if max(max(camera.key_color.r, camera.key_color.g), camera.key_color.b) > 0.0 {
        let sun = normalize(camera.sun_dir.xyz);
        let n_dot_l = dot(normal, sun);
        if n_dot_l > 0.0 {
            let origin = position + lift;
            let light = camera.key_color.rgb * n_dot_l;
            let in_cascades = sun_shadow_in_cascades(origin);
            if in_cascades >= 0.0 {
                known = light * in_cascades;
            } else {
                shadow = RtShadowRay(light, origin, sun, 1e5);
            }
        }
    }
    if world_has(OFF_LOCAL_LIGHTS) {
        let local_count = u32(camera.local_meta.x);
        let node_count = select(0u, local_count * 2u - 1u, local_count > 0u);
        var node_index = 0u;
        loop {
            if node_index >= node_count { break; }
            let node = t_light_tree.nodes[node_index];
            if any(position < node.low) || any(position > node.high) {
                node_index = node.escape;
                continue;
            }
            node_index += 1u;
            if node.light == 0u { continue; }
            known += rt_lamp(node.light - 1u, position, normal, lift);
        }
    }
    return RtDirect(known, shadow);
}

struct RtShading {
    color: vec3<f32>,
    shadow: RtShadowRay,
}

fn rt_shade(hit: RtHit, direction: vec3<f32>, footprint: f32) -> RtShading {
    let surface = rt_surface(hit, footprint);
    let n = hit.normal;
    let view = -direction;
    let realistic = realistic_lighting_on();
    let lift = n * (0.02 + hit.t * 0.002);

    let direct = rt_direct(hit.position, n, lift);

    var indirect: vec3<f32>;
    var sky_share = 1.0;
    if realistic {
        let up_amount = 0.5 + 0.5 * n.y;
        let hemisphere = camera.ambient.rgb * mix(0.3, 1.0, up_amount);
        indirect = hemisphere + environment_diffuse(n) * camera.lighting_params.z;
        let gi_sampled = gi_light_diffuse(hit.position, n, view);
        if gi_sampled.weight > 0.0 {
            let gi_sky = gi_sampled.light.a;
            let gi_indirect = (gi_sampled.light.rgb + camera.indoor_ambient.rgb * (1.0 - gi_sky)) * gi.tune.x;
            indirect = mix(indirect, gi_indirect, gi_sampled.weight);
            sky_share = mix(1.0, gi_sky, gi_sampled.weight);
        }
    } else {
        let sun = normalize(camera.sun_dir.xyz);
        let fill = max(dot(n, normalize(vec3<f32>(-sun.x, 0.35, -sun.z))), 0.0);
        indirect = camera.ambient.rgb + fill * camera.fill_color.rgb;
    }

    let diffuse = surface.albedo * (1.0 - surface.reflectance) * (1.0 - surface.metallic);
    var color = diffuse * (direct.known + indirect) + surface.emission;
    let f0 = mix(vec3<f32>(0.04), surface.albedo, surface.metallic);
    let n_dot_v = clamp(dot(n, view), 1e-3, 1.0);
    let om = 1.0 - n_dot_v;
    let om2 = om * om;
    let fresnel = f0 + (vec3<f32>(1.0) - f0) * (om2 * om2 * om) * (1.0 - surface.roughness);
    let mirrored = max(fresnel, vec3<f32>(surface.reflectance));
    color += environment_reflection(reflect(direction, n), surface.roughness) * mirrored * sky_share
        * select(1.0, camera.lighting_params.w, realistic);
    var shadow = direct.shadow;
    shadow.light *= diffuse;
    return RtShading(color, shadow);
}
