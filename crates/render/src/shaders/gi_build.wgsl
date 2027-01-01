struct GiBuildStep {
    cascade: u32,
    unused_a: u32,
    unused_b: u32,
    unused_c: u32,
}

@group(0) @binding(0) var<uniform> build: GiBuildStep;
@group(0) @binding(1) var<storage, read> scratch: array<u32>;
@group(0) @binding(2) var<storage, read_write> voxels: array<u32>;
@group(0) @binding(3) var<storage, read_write> flood_a: array<u32>;
@group(0) @binding(4) var<storage, read_write> flood_b: array<u32>;
@group(0) @binding(5) var sdf_out: texture_storage_3d<rgba8unorm, write>;
@group(0) @binding(6) var<storage, read_write> slots: array<u32>;
@group(0) @binding(7) var<storage, read_write> slot_counts: array<atomic<u32>>;
@group(0) @binding(8) var<storage, read_write> states: array<vec4<f32>>;

fn local_index(voxel: vec3<u32>) -> u32 {
    let n = gi_res();
    return (voxel.z * n + voxel.y) * n + voxel.x;
}

fn pack_voxel(voxel: vec3<u32>) -> u32 {
    return voxel.x | (voxel.y << 10u) | (voxel.z << 20u);
}

fn in_grid(id: vec3<u32>) -> bool {
    return all(id < vec3<u32>(gi_res()));
}

@compute @workgroup_size(4, 4, 4)
fn resolve(@builtin(global_invocation_id) id: vec3<u32>) {
    if !in_grid(id) {
        return;
    }
    let local = local_index(id);
    let words = local * 4u;
    let count = scratch[words + 1u] >> 16u;
    let target_index = gi_voxel_index(build.cascade, id);
    if count == 0u {
        voxels[target_index] = 0u;
        return;
    }
    let inverse = 1.0 / (f32(count) * 255.0);
    let albedo = vec3<f32>(
        f32(scratch[words] & 0xffffu),
        f32(scratch[words] >> 16u),
        f32(scratch[words + 1u] & 0xffffu),
    ) * inverse;
    let root = vec3<u32>(sqrt(clamp(albedo, vec3<f32>(0.0), vec3<f32>(1.0))) * 255.0 + vec3<f32>(0.5));
    let faces = scratch[words + 3u] & 63u;
    var slot = atomicAdd(&slot_counts[build.cascade], 1u);
    if slot >= gi.frame.y {
        slot = GI_NO_SLOT;
    } else {
        let base = gi_slot_base(build.cascade, slot);
        slots[base] = pack_voxel(id);
        slots[base + 1u] = root.r | (root.g << 8u) | (root.b << 16u);
        slots[base + 2u] = scratch[words + 2u];
        slots[base + 3u] = faces;
    }
    voxels[target_index] = slot | (faces << 24u) | GI_OCCUPIED;
}

const ROW: u32 = 128u;
const RANGE: i32 = 16;
const FAR: f32 = 1e6;
const MAX_SQ: f32 = 256.0;

var<workgroup> row_values: array<f32, ROW>;
var<workgroup> row_has_near: atomic<u32>;

fn row_min(along: u32) -> f32 {
    let n = i32(gi_res());
    let i = i32(along);
    var best = row_values[along];
    if best <= 0.0 {
        return 0.0;
    }
    for (var d = 1; d <= RANGE; d += 1) {
        let d2 = f32(d * d);
        if d2 >= best {
            break;
        }
        if i - d >= 0 {
            best = min(best, row_values[i - d] + d2);
        }
        if i + d < n {
            best = min(best, row_values[i + d] + d2);
        }
    }
    return best;
}

@compute @workgroup_size(128)
fn distance_x(@builtin(local_invocation_index) along: u32, @builtin(workgroup_id) group: vec3<u32>) {
    let n = gi_res();
    let y = group.x;
    let z = group.y;
    if along == 0u {
        atomicStore(&row_has_near, 0u);
    }
    workgroupBarrier();
    if along < n {
        let word = voxels[gi_voxel_index(build.cascade, vec3<u32>(along, y, z))];
        let occupied = (word & GI_OCCUPIED) != 0u;
        row_values[along] = select(FAR, 0.0, occupied);
        if occupied {
            atomicStore(&row_has_near, 1u);
        }
    }
    workgroupBarrier();
    if along < n {
        let out_index = (z * n + along) * n + y;
        let value = select(FAR, row_min(along), atomicLoad(&row_has_near) != 0u);
        flood_a[out_index] = bitcast<u32>(value);
    }
}

@compute @workgroup_size(128)
fn distance_y(@builtin(local_invocation_index) along: u32, @builtin(workgroup_id) group: vec3<u32>) {
    let n = gi_res();
    let x = group.x;
    let z = group.y;
    if along == 0u {
        atomicStore(&row_has_near, 0u);
    }
    workgroupBarrier();
    if along < n {
        let v = bitcast<f32>(flood_a[(z * n + x) * n + along]);
        row_values[along] = v;
        if v < MAX_SQ {
            atomicStore(&row_has_near, 1u);
        }
    }
    workgroupBarrier();
    if along < n {
        let out_index = (along * n + x) * n + z;
        let value = select(FAR, row_min(along), atomicLoad(&row_has_near) != 0u);
        flood_b[out_index] = bitcast<u32>(value);
    }
}

@compute @workgroup_size(128)
fn distance_z(@builtin(local_invocation_index) along: u32, @builtin(workgroup_id) group: vec3<u32>) {
    let n = gi_res();
    let x = group.x;
    let y = group.y;
    if along == 0u {
        atomicStore(&row_has_near, 0u);
    }
    workgroupBarrier();
    if along < n {
        let v = bitcast<f32>(flood_b[(y * n + x) * n + along]);
        row_values[along] = v;
        if v < MAX_SQ {
            atomicStore(&row_has_near, 1u);
        }
    }
    workgroupBarrier();
    if along < n {
        let layer = vec3<u32>(x, y, along + build.cascade * n);
        let dist_norm = select(
            1.0,
            min(sqrt(row_min(along)), GI_SDF_RANGE) / GI_SDF_RANGE,
            atomicLoad(&row_has_near) != 0u,
        );
        textureStore(sdf_out, layer, vec4<f32>(dist_norm, 0.0, 0.0, 0.0));
    }
}

@compute @workgroup_size(8, 8, 1)
fn rain_columns(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = gi_res();
    if id.x >= n || id.y >= n {
        return;
    }
    let c = build.cascade;
    var top = -1e9;
    for (var y = i32(n) - 1; y >= 0; y -= 1) {
        if (voxels[gi_voxel_index(c, vec3<u32>(id.x, u32(y), id.y))] & GI_OCCUPIED) != 0u {
            top = gi.cascades[c].origin.y + f32(y + 1) * gi_voxel_size(c);
            break;
        }
    }
    states[gi_rain_column(c, id.xy)] = vec4<f32>(top, 0.0, 0.0, 0.0);
}
