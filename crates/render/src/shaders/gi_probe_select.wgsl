@group(1) @binding(5) var<storage, read_write> states: array<vec4<f32>>;
@group(1) @binding(6) var<storage, read_write> keys: array<vec4<i32>>;
@group(1) @binding(7) var<storage, read_write> update_list: array<u32>;
@group(1) @binding(8) var<storage, read_write> dispatch_args: array<atomic<u32>>;

const GI_MAX_UPDATES: u32 = 16384u;

fn field(c: u32, p: vec3<f32>) -> f32 {
    return gi_sdf_at(c, p);
}

fn relocate(c: u32, base: vec3<f32>) -> vec3<f32> {
    let spacing = gi_probe_spacing(c);
    let wanted = 0.4 * spacing;
    let here = field(c, base);
    if here >= wanted {
        return vec3<f32>(0.0);
    }
    let e = 0.5 * gi_voxel_size(c);
    let slope = vec3<f32>(
        field(c, base + vec3<f32>(e, 0.0, 0.0)) - field(c, base - vec3<f32>(e, 0.0, 0.0)),
        field(c, base + vec3<f32>(0.0, e, 0.0)) - field(c, base - vec3<f32>(0.0, e, 0.0)),
        field(c, base + vec3<f32>(0.0, 0.0, e)) - field(c, base - vec3<f32>(0.0, 0.0, e)),
    );
    var direction = vec3<f32>(0.0, 1.0, 0.0);
    if dot(slope, slope) > 1e-8 {
        direction = normalize(slope);
    }
    var best = vec3<f32>(0.0);
    var best_distance = here;
    for (var step = 1u; step <= 6u; step += 1u) {
        let offset = direction * (0.45 * spacing * f32(step) / 6.0);
        let distance = field(c, base + offset);
        if distance > best_distance {
            best_distance = distance;
            best = offset;
        }
        if distance >= wanted {
            break;
        }
    }
    return best;
}

@compute @workgroup_size(64)
fn select_probes(@builtin(global_invocation_id) id: vec3<u32>) {
    let count = gi_probe_count();
    let probe = id.x;
    if probe >= count * gi_cascade_count() {
        return;
    }
    let c = probe / count;
    let k = gi_slot_probe(c, probe % count);
    let key = keys[probe];
    let fresh = any(key.xyz != k) || key.w <= 0 || (gi.frame.w & 2u) != 0u;
    if fresh {
        keys[probe] = vec4<i32>(k, 0);
    }
    let base = gi_probe_position(c, k);
    let spacing = gi_probe_spacing(c);
    let due = fresh || (probe + gi.frame.x) % gi_period(c) == 0u;
    if !due {
        return;
    }
    if field(c, base) > 1.8 * spacing {
        if fresh {
            states[probe] = vec4<f32>(0.0, 0.0, 0.0, 0.0);
        }
        return;
    }
    var state = states[probe];
    var offset = state.xyz;
    if fresh || field(c, base + offset) < 0.25 * spacing {
        offset = relocate(c, base);
    }
    let restart = fresh || any(offset != state.xyz);
    if restart {
        keys[probe].w = 0;
        state.w = 0.0;
    }
    states[probe] = vec4<f32>(offset, state.w);
    let listed = atomicAdd(&dispatch_args[1], 1u);
    if listed >= GI_MAX_UPDATES {
        atomicSub(&dispatch_args[1], 1u);
        return;
    }
    atomicAdd(&dispatch_args[3], 1u);
    let phase = select(u32(key.w) % GI_PHASES, 0u, restart);
    update_list[listed] = probe * GI_PHASES + phase;
}
