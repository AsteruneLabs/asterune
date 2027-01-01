struct DecalData {
    data: array<vec4<f32>>,
}

@group(0) @binding(48) var<storage, read> decal_data: DecalData;
@group(0) @binding(49) var t_decals: texture_2d_array<f32>;

const MAX_DECAL_HITS: u32 = 8u;

struct DecalSurface {
    albedo: vec3<f32>,
    normal: vec3<f32>,
    roughness: f32,
    metallic: f32,
    occlusion: f32,
}

fn decal_srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

fn decal_angle_fade(facing: f32, angle_fade: f32) -> f32 {
    if angle_fade <= 0.0 {
        return 1.0;
    }
    return smoothstep(0.0, angle_fade, facing);
}

fn apply_decals(
    world_pos: vec3<f32>,
    world_pos_dx: vec3<f32>,
    world_pos_dy: vec3<f32>,
    geometric_normal: vec3<f32>,
    surface: DecalSurface,
) -> DecalSurface {
    let header = decal_data.data[0];
    let count = u32(header.x);
    if !world_has(OFF_DECALS) || count == 0u {
        return surface;
    }
    let node_count = u32(header.y);
    let node_offset = u32(header.z);
    let decal_offset = u32(header.w);
    var hits: array<u32, 8>;
    var hit_count = 0u;
    var node = 0u;
    loop {
        if node >= node_count || hit_count >= MAX_DECAL_HITS {
            break;
        }
        let low = decal_data.data[node_offset + node * 2u];
        let high = decal_data.data[node_offset + node * 2u + 1u];
        if any(world_pos < low.xyz) || any(world_pos > high.xyz) {
            node = u32(high.w);
            continue;
        }
        node += 1u;
        let leaf = u32(low.w);
        if leaf == 0u {
            continue;
        }
        let index = leaf - 1u;
        let base = decal_offset + index * 5u;
        let p = vec3<f32>(
            dot(decal_data.data[base].xyz, world_pos) + decal_data.data[base].w,
            dot(decal_data.data[base + 1u].xyz, world_pos) + decal_data.data[base + 1u].w,
            dot(decal_data.data[base + 2u].xyz, world_pos) + decal_data.data[base + 2u].w,
        );
        if all(abs(p) <= vec3<f32>(0.5)) {
            hits[hit_count] = index;
            hit_count += 1u;
        }
    }
    if hit_count == 0u {
        return surface;
    }
    for (var i = 1u; i < hit_count; i++) {
        let key = hits[i];
        var j = i;
        loop {
            if j == 0u || hits[j - 1u] <= key {
                break;
            }
            hits[j] = hits[j - 1u];
            j -= 1u;
        }
        hits[j] = key;
    }
    var result = surface;
    for (var i = 0u; i < hit_count; i++) {
        let base = decal_offset + hits[i] * 5u;
        let row_x = decal_data.data[base];
        let row_y = decal_data.data[base + 1u];
        let row_z = decal_data.data[base + 2u];
        let tint = decal_data.data[base + 3u];
        let layers = decal_data.data[base + 4u];
        let p = vec3<f32>(
            dot(row_x.xyz, world_pos) + row_x.w,
            dot(row_y.xyz, world_pos) + row_y.w,
            dot(row_z.xyz, world_pos) + row_z.w,
        );
        let uv = vec2<f32>(p.x + 0.5, p.z + 0.5);
        let axis_x = normalize(row_x.xyz);
        let axis_y = normalize(row_y.xyz);
        let axis_z = normalize(row_z.xyz);
        let facing = dot(geometric_normal, axis_y);
        let angle = decal_angle_fade(facing, layers.w);
        let depth = 1.0 - smoothstep(0.38, 0.5, abs(p.y));
        let dx = vec2<f32>(dot(row_x.xyz, world_pos_dx), dot(row_z.xyz, world_pos_dx));
        let dy = vec2<f32>(dot(row_x.xyz, world_pos_dy), dot(row_z.xyz, world_pos_dy));
        let color = textureSampleGrad(t_decals, s_material, uv, i32(layers.x), dx, dy);
        let coverage = clamp(color.a * tint.w * angle * depth, 0.0, 1.0);
        if coverage <= 0.001 {
            continue;
        }
        result.albedo = mix(result.albedo, decal_srgb_to_linear(color.rgb) * tint.rgb, coverage);
        if layers.y >= 0.0 {
            let encoded = textureSampleGrad(t_decals, s_material, uv, i32(layers.y), dx, dy).xyz * 2.0 - vec3<f32>(1.0);
            let bent = axis_x * encoded.x - axis_z * encoded.y;
            result.normal = normalize(result.normal + bent * coverage);
        }
        if layers.z >= 0.0 {
            let packed = textureSampleGrad(t_decals, s_material, uv, i32(layers.z), dx, dy);
            result.occlusion = mix(result.occlusion, packed.r, coverage);
            result.roughness = mix(result.roughness, clamp(packed.g, 0.03, 1.0), coverage);
            result.metallic = mix(result.metallic, packed.b, coverage);
        }
    }
    return result;
}
