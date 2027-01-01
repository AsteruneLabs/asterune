@group(1) @binding(0) var t_gi_sdf: texture_3d<f32>;
@group(1) @binding(1) var s_gi_sdf: sampler;
@group(1) @binding(2) var<storage, read> gi_voxels: array<u32>;

const GI_MAX_STEPS: u32 = 160u;
const GI_HIT: f32 = 0.55;

fn gi_sdf_at(c: u32, p: vec3<f32>) -> f32 {
    let n = f32(gi_res());
    let local = gi_local(c, p);
    let z = clamp(local.z, 0.5, n - 0.5) + f32(c) * n;
    let uvw = vec3<f32>(local.x / n, local.y / n, z / (n * f32(gi_cascade_count())));
    return textureSampleLevel(t_gi_sdf, s_gi_sdf, uvw, 0.0).r * GI_SDF_RANGE * gi_voxel_size(c);
}

fn gi_cascade_at(first: u32, p: vec3<f32>) -> u32 {
    var c = first;
    loop {
        if c >= gi_cascade_count() || gi_inside(c, p, 1.0) {
            break;
        }
        c += 1u;
    }
    return c;
}

struct GiHit {
    position: vec3<f32>,
    distance: f32,
    cascade: u32,
    hit: bool,
}

fn gi_march(origin: vec3<f32>, direction: vec3<f32>, first: u32, reach: f32) -> GiHit {
    let cascades = gi_cascade_count();
    let n = f32(gi_res());
    let inv_n = 1.0 / n;
    let inv_total_z = 1.0 / (n * f32(cascades));
    let low_bound = vec3<f32>(1.0);
    let high_bound = vec3<f32>(n - 1.0);
    var t = 0.0;
    var c = gi_cascade_at(first, origin);
    if c >= cascades {
        return GiHit(origin, 0.0, c, false);
    }
    var c_origin = gi.cascades[c].origin.xyz;
    var voxel = gi.cascades[c].origin.w;
    var inv_voxel = 1.0 / voxel;
    var c_z_base = f32(c) * n;
    for (var step = 0u; step < GI_MAX_STEPS; step += 1u) {
        let p = origin + direction * t;
        var local = (p - c_origin) * inv_voxel;
        if any(local < low_bound) || any(local > high_bound) {
            c = gi_cascade_at(c + 1u, p);
            if c >= cascades {
                return GiHit(p, t, c, false);
            }
            c_origin = gi.cascades[c].origin.xyz;
            voxel = gi.cascades[c].origin.w;
            inv_voxel = 1.0 / voxel;
            c_z_base = f32(c) * n;
            local = (p - c_origin) * inv_voxel;
        }
        let z = clamp(local.z, 0.5, n - 0.5) + c_z_base;
        let uvw = vec3<f32>(local.x * inv_n, local.y * inv_n, z * inv_total_z);
        let d_voxels = textureSampleLevel(t_gi_sdf, s_gi_sdf, uvw, 0.0).r * GI_SDF_RANGE;
        if d_voxels < GI_HIT {
            return GiHit(p, t, c, true);
        }
        t += max(d_voxels - 0.75, 0.35) * voxel;
        if t > reach {
            break;
        }
    }
    return GiHit(origin + direction * t, t, c, false);
}

fn gi_visibility(origin: vec3<f32>, direction: vec3<f32>, first: u32, reach: f32) -> f32 {
    let cascades = gi_cascade_count();
    let n = f32(gi_res());
    let inv_n = 1.0 / n;
    let inv_total_z = 1.0 / (n * f32(cascades));
    let low_bound = vec3<f32>(1.0);
    let high_bound = vec3<f32>(n - 1.0);
    var t = 0.0;
    var c = gi_cascade_at(first, origin);
    if c >= cascades {
        return 1.0;
    }
    var c_origin = gi.cascades[c].origin.xyz;
    var voxel = gi.cascades[c].origin.w;
    var inv_voxel = 1.0 / voxel;
    var c_z_base = f32(c) * n;
    var open = 1.0;
    for (var step = 0u; step < GI_MAX_STEPS; step += 1u) {
        let p = origin + direction * t;
        var local = (p - c_origin) * inv_voxel;
        if any(local < low_bound) || any(local > high_bound) {
            c = gi_cascade_at(c + 1u, p);
            if c >= cascades {
                return open;
            }
            c_origin = gi.cascades[c].origin.xyz;
            voxel = gi.cascades[c].origin.w;
            inv_voxel = 1.0 / voxel;
            c_z_base = f32(c) * n;
            local = (p - c_origin) * inv_voxel;
        }
        let z = clamp(local.z, 0.5, n - 0.5) + c_z_base;
        let uvw = vec3<f32>(local.x * inv_n, local.y * inv_n, z * inv_total_z);
        let d_voxels = textureSampleLevel(t_gi_sdf, s_gi_sdf, uvw, 0.0).r * GI_SDF_RANGE;
        if d_voxels < GI_HIT {
            return 0.0;
        }
        if t > voxel * 2.0 {
            open = min(open, clamp((d_voxels - GI_HIT) * voxel / (0.08 * t), 0.0, 1.0));
        }
        t += max(d_voxels - 0.75, 0.35) * voxel;
        if t > reach {
            break;
        }
    }
    return open;
}

fn gi_voxel_word(c: u32, voxel: vec3<i32>) -> u32 {
    let n = i32(gi_res());
    if any(voxel < vec3<i32>(0)) || any(voxel >= vec3<i32>(n)) {
        return 0u;
    }
    return gi_voxels[gi_voxel_index(c, vec3<u32>(voxel))];
}
