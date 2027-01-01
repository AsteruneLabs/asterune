@group(1) @binding(3) var<storage, read> gi_slots: array<u32>;
@group(1) @binding(4) var<storage, read_write> gi_rays: array<vec2<u32>>;
@group(1) @binding(7) var<storage, read> gi_update_list: array<u32>;

const GI_MISS: f32 = 1e5;

fn gi_sky(direction: vec3<f32>) -> vec3<f32> {
    return textureSampleLevel(t_environment, s_environment, direction, gi.params.z).rgb * gi.params.y;
}

@compute @workgroup_size(64)
fn trace(@builtin(global_invocation_id) id: vec3<u32>, @builtin(workgroup_id) group: vec3<u32>) {
    let rays = gi.shape.w;
    let ray = id.x;
    if ray >= rays {
        return;
    }
    let listed = group.y;
    let entry = gi_update_list[listed];
    let probe = entry / GI_PHASES;
    let count = gi_probe_count();
    let c = probe / count;
    if c >= gi_cascade_count() {
        return;
    }
    let k = gi_slot_probe(c, probe % count);
    let state = gi_probe_states[probe];
    let origin = gi_probe_position(c, k) + state.xyz;
    let direction = gi_ray_direction(ray, rays, entry);
    let reach = gi_voxel_size(gi_cascade_count() - 1u) * f32(gi_res()) * 1.5;
    let hit = gi_march(origin, direction, c, reach);
    var result: vec4<f32>;
    if hit.hit {
        let surface = gi_hit_light(hit.cascade, hit.position, direction);
        if surface.a > 0.5 {
            result = vec4<f32>(0.0, 0.0, 0.0, -max(hit.distance, 1e-3));
        } else {
            result = vec4<f32>(surface.rgb, max(hit.distance, 1e-3));
        }
    } else {
        result = vec4<f32>(gi_sky(direction), GI_MISS);
    }
    gi_rays[listed * rays + ray] = vec2<u32>(gi_pack_rgb9e5(result.rgb), bitcast<u32>(result.a));
}
