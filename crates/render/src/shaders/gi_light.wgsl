@group(1) @binding(3) var<storage, read_write> gi_slots: array<u32>;
@group(1) @binding(6) var<storage, read> gi_slot_counts: array<u32>;

struct GiLightStep {
    cascade: u32,
    unused_a: u32,
    unused_b: u32,
    unused_c: u32,
}
@group(1) @binding(5) var<uniform> gi_light_step: GiLightStep;

fn gi_indirect_at(position: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    let sampled = gi_light_diffuse(position, normal, normal);
    if sampled.weight <= 0.0 {
        return vec3<f32>(0.0);
    }
    let sky = sampled.light.a;
    return (sampled.light.rgb + camera.indoor_ambient.rgb * (1.0 - sky)) * gi.tune.x
        * sampled.weight;
}

fn gi_lamp(index: u32, position: vec3<f32>, normal: vec3<f32>, cascade: u32) -> vec3<f32> {
    let lamp = diffuse_lamp(index, position, normal);
    if max3(lamp.light) <= 0.0 {
        return vec3<f32>(0.0);
    }
    if t_local_lights.lights[index].data[3].y != 0.0 {
        return lamp.light * lamp_visibility_fast(index, position);
    }
    let reach = max(lamp.distance - gi_voxel_size(cascade), 0.0);
    return lamp.light * gi_visibility(position, lamp.direction, cascade, reach);
}

fn gi_lamps(position: vec3<f32>, normal: vec3<f32>, cascade: u32) -> vec3<f32> {
    var light = vec3<f32>(0.0);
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
        light += gi_lamp(node.light - 1u, position, normal, cascade);
    }
    return light;
}

@compute @workgroup_size(64)
fn light(@builtin(global_invocation_id) id: vec3<u32>) {
    let c = gi_light_step.cascade;
    let slot = id.x;
    if slot >= min(gi_slot_counts[c], gi.frame.y) {
        return;
    }
    let base = gi_slot_base(c, slot);
    let packed = gi_slots[base];
    let voxel_id = vec3<f32>(f32(packed & 1023u), f32((packed >> 10u) & 1023u), f32((packed >> 20u) & 1023u));
    let albedo = gi_unpack_albedo(gi_slots[base + 1u]);
    let emission = gi_unpack_rgb9e5(gi_slots[base + 2u]);
    let faces = gi_slots[base + 3u] & 63u;
    let voxel = gi_voxel_size(c);
    let center = gi.cascades[c].origin.xyz + (voxel_id + vec3<f32>(0.5)) * voxel;

    let sun_on = camera.ambient.a > 0.5 && dot(camera.key_color.rgb, vec3<f32>(1.0)) > 0.0;
    var sun = vec3<f32>(0.0, 1.0, 0.0);
    var sun_light = vec3<f32>(0.0);
    if sun_on {
        sun = normalize(camera.sun_dir.xyz);
        var lit_side = vec3<f32>(0.0);
        for (var face = 0u; face < GI_FACES; face += 1u) {
            let normal = gi_face_normal(face);
            if (faces & (1u << face)) != 0u && dot(normal, sun) > 0.0 {
                lit_side += normal;
            }
        }
        if dot(lit_side, lit_side) > 0.0 {
            let start = center + normalize(lit_side) * voxel * 1.01 + sun * voxel * 0.5;
            let visible = gi_visibility(start, sun, c, 4096.0) * cloud_shadow(center);
            sun_light = camera.key_color.rgb * visible;
        }
    }
    let bounce = gi.params.w;
    for (var face = 0u; face < GI_FACES; face += 1u) {
        if (faces & (1u << face)) == 0u {
            gi_slots[base + 4u + face] = 0u;
            continue;
        }
        let normal = gi_face_normal(face);
        let surface = center + normal * voxel * 0.5;
        var arriving = sun_light * max(dot(normal, sun), 0.0);
        arriving += gi_lamps(surface + normal * voxel * 0.25, normal, c);
        arriving += gi_indirect_at(surface, normal) * bounce;
        gi_slots[base + 4u + face] = gi_pack_rgb9e5(albedo * arriving + emission);
    }
}
