fn gi_face_light(c: u32, word: u32, face: u32) -> vec3<f32> {
    let slot = gi_word_slot(word);
    if slot == GI_NO_SLOT {
        return vec3<f32>(0.0);
    }
    return gi_unpack_rgb9e5(gi_slots[gi_slot_base(c, slot) + 4u + face]);
}

fn gi_hit_light(c: u32, p: vec3<f32>, direction: vec3<f32>) -> vec4<f32> {
    let local = gi_local(c, p) - vec3<f32>(0.5);
    let base = vec3<i32>(floor(local));
    let fraction = local - floor(local);
    var light = vec3<f32>(0.0);
    var front = 0.0;
    var back = 0.0;
    for (var corner = 0u; corner < 8u; corner += 1u) {
        let offset = vec3<u32>(corner & 1u, (corner >> 1u) & 1u, (corner >> 2u) & 1u);
        let voxel = base + vec3<i32>(offset);
        let word = gi_voxel_word(c, voxel);
        if (word & GI_OCCUPIED) == 0u {
            continue;
        }
        let corner_weight = mix(vec3<f32>(1.0) - fraction, fraction, vec3<f32>(offset));
        let weight = max(corner_weight.x * corner_weight.y * corner_weight.z, 1e-3);
        let faces = gi_faces(word);
        var facing_light = vec3<f32>(0.0);
        var facing = 0.0;
        var away = 0.0;
        for (var axis = 0u; axis < 3u; axis += 1u) {
            let along = direction[axis];
            let share = along * along;
            let toward = axis * 2u + select(0u, 1u, along > 0.0);
            let behind = axis * 2u + select(1u, 0u, along > 0.0);
            if (faces & (1u << toward)) != 0u {
                facing_light += gi_face_light(c, word, toward) * share;
                facing += share;
            }
            if (faces & (1u << behind)) != 0u {
                away += share;
            }
        }
        if facing > 1e-4 {
            light += facing_light / facing * weight;
            front += weight;
        } else if away > 0.0 {
            back += weight;
        }
    }
    if front > 0.0 {
        return vec4<f32>(light / front, 0.0);
    }
    if back > 0.0 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    return vec4<f32>(0.0);
}

