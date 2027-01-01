@group(0) @binding(0) var rm_motion: texture_2d<f32>;
@group(0) @binding(1) var rm_tiles_out: texture_storage_2d<rgba16float, write>;

var<workgroup> rm_min: array<vec2<f32>, 256>;
var<workgroup> rm_max: array<vec2<f32>, 256>;

@compute @workgroup_size(16, 16, 1)
fn reduce_motion(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    let tiles_size = textureDimensions(rm_tiles_out);
    let motion_size = vec2<i32>(textureDimensions(rm_motion));
    let base = vec2<i32>(group.xy * 32u + local.xy * 2u);
    var lo = vec2<f32>(1e9);
    var hi = vec2<f32>(-1e9);
    for (var dy = 0; dy < 2; dy += 1) {
        for (var dx = 0; dx < 2; dx += 1) {
            let p = base + vec2<i32>(dx, dy);
            if p.x < motion_size.x && p.y < motion_size.y {
                let m = textureLoad(rm_motion, p, 0);
                if m.a > 0.0 {
                    lo = min(lo, m.rg);
                    hi = max(hi, m.rg);
                }
            }
        }
    }
    rm_min[index] = lo;
    rm_max[index] = hi;
    workgroupBarrier();
    for (var stride = 128u; stride > 0u; stride >>= 1u) {
        if index < stride {
            rm_min[index] = min(rm_min[index], rm_min[index + stride]);
            rm_max[index] = max(rm_max[index], rm_max[index + stride]);
        }
        workgroupBarrier();
    }
    if index == 0u && all(group.xy < tiles_size) {
        textureStore(rm_tiles_out, vec2<i32>(group.xy), vec4<f32>(rm_min[0], rm_max[0]));
    }
}
