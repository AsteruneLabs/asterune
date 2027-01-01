struct GiVoxelTarget {
    origin: vec4<f32>,
    size: vec4<u32>,
}

@group(3) @binding(0) var<uniform> gi_target: GiVoxelTarget;
@group(3) @binding(1) var<storage, read_write> gi_scratch: array<atomic<u32>>;

const GI_SCRATCH_WORDS: u32 = 4u;

fn gi_face_bits(normal: vec3<f32>) -> u32 {
    var bits = 0u;
    for (var axis = 0u; axis < 3u; axis += 1u) {
        if normal[axis] > 0.3 {
            bits |= 1u << (axis * 2u);
        } else if normal[axis] < -0.3 {
            bits |= 1u << (axis * 2u + 1u);
        }
    }
    if bits == 0u {
        bits = 4u;
    }
    return bits;
}

fn gi_deposit(world_pos: vec3<f32>, normal: vec3<f32>, albedo: vec3<f32>, emission: vec3<f32>) {
    let n = i32(gi_target.size.x);
    let inside = world_pos - normal * (0.02 * gi_target.origin.w);
    let voxel = vec3<i32>(floor((inside - gi_target.origin.xyz) / gi_target.origin.w));
    if any(voxel < vec3<i32>(0)) || any(voxel >= vec3<i32>(n)) {
        return;
    }
    let index = u32((voxel.z * n + voxel.y) * n + voxel.x) * GI_SCRATCH_WORDS;
    let colour = vec3<u32>(clamp(albedo, vec3<f32>(0.0), vec3<f32>(1.0)) * 255.0 + vec3<f32>(0.5));
    atomicAdd(&gi_scratch[index], colour.r | (colour.g << 16u));
    atomicAdd(&gi_scratch[index + 1u], colour.b | (1u << 16u));
    if max(max(emission.r, emission.g), emission.b) > 0.0 {
        atomicMax(&gi_scratch[index + 2u], gi_pack_rgb9e5(emission));
    }
    atomicOr(&gi_scratch[index + 3u], gi_face_bits(normal));
}

fn gi_emissive_mask(in: VertOut, dx: vec2<f32>, dy: vec2<f32>) -> vec3<f32> {
    let maps = surface_maps(in.part_meta.x);
    if !world_has(OFF_SURFACE_MAPS) || (maps & SURFACE_APPEARANCE) == 0u {
        return vec3<f32>(1.0);
    }
    if (maps & SURFACE_EMISSIVE_COLOR) != 0u {
        return textureSampleGrad(t_surface_emission, s_diffuse, in.uv, dx, dy).rgb;
    }
    if (maps & SURFACE_EMISSIVE) != 0u {
        return vec3<f32>(textureSampleGrad(t_surface_maps, s_diffuse, in.uv, dx, dy).a);
    }
    if (maps & SURFACE_EMISSIVE_MISSING) != 0u {
        return vec3<f32>(0.0);
    }
    return vec3<f32>(1.0);
}

@fragment
fn fs_gi_voxelize(from_vertex: Carried) -> @location(0) vec4<f32> {
    let in = received(from_vertex);
    let dx = dpdx(in.uv);
    let dy = dpdy(in.uv);
    if in.part_meta.y == 6u {
        return vec4<f32>(0.0);
    }
    var albedo = in.base_color;
    let material = material_entry(in.part_meta.z);
    let emission_strength = material.emission;
    if has_colour_texture(in.part_meta.x) {
        albedo *= textureSampleGrad(t_diffuse, s_diffuse, in.uv, dx, dy);
    }
    let maps = surface_maps(in.part_meta.x);
    if ((maps >> 6u) & 3u) == 2u && albedo.a < f32((maps >> 8u) & 65535u) / 32767.0 {
        return vec4<f32>(0.0);
    }
    let colour = albedo.rgb * material.tint.rgb;
    let emission = colour * emission_strength + material.emissive.rgb * gi_emissive_mask(in, dx, dy);
    gi_deposit(in.world_pos, normalize(in.world_normal), colour, emission);
    return vec4<f32>(0.0);
}
