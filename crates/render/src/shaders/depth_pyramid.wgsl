@group(0) @binding(0) var scene_depth: texture_depth_multisampled_2d;
@group(0) @binding(1) var level_zero: texture_storage_2d<r32float, write>;

fn load_scene_depth(coord: vec2<i32>) -> f32 {
    var nearest = 0.0;
    for (var sample = 0; sample < SCENE_SAMPLES; sample += 1) {
        nearest = max(nearest, textureLoad(scene_depth, coord, sample));
    }
    return nearest;
}

@compute @workgroup_size(8, 8, 1)
fn copy_depth(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(scene_depth);
    if any(id.xy >= size) {
        return;
    }
    textureStore(level_zero, vec2<i32>(id.xy), vec4<f32>(load_scene_depth(vec2<i32>(id.xy)), 0.0, 0.0, 0.0));
}

@group(0) @binding(4) var level_one: texture_storage_2d<r32float, write>;
@group(0) @binding(5) var level_two: texture_storage_2d<r32float, write>;
@group(0) @binding(6) var level_three: texture_storage_2d<r32float, write>;

var<workgroup> depth_tile1: array<array<f32, 8>, 8>;
var<workgroup> depth_tile2: array<array<f32, 4>, 4>;

@compute @workgroup_size(8, 8, 1)
fn copy_depth_4(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
) {
    let size0 = vec2<i32>(textureDimensions(scene_depth));
    let p1 = vec2<i32>(wg.xy * 8u + local.xy);
    let p0 = p1 * 2;
    var q1 = 0.0;
    if p0.x < size0.x && p0.y < size0.y {
        let d00 = load_scene_depth(p0);
        let d10 = load_scene_depth(p0 + vec2<i32>(1, 0));
        let d01 = load_scene_depth(p0 + vec2<i32>(0, 1));
        let d11 = load_scene_depth(p0 + vec2<i32>(1, 1));
        textureStore(level_zero, p0, vec4<f32>(d00, 0.0, 0.0, 0.0));
        textureStore(level_zero, p0 + vec2<i32>(1, 0), vec4<f32>(d10, 0.0, 0.0, 0.0));
        textureStore(level_zero, p0 + vec2<i32>(0, 1), vec4<f32>(d01, 0.0, 0.0, 0.0));
        textureStore(level_zero, p0 + vec2<i32>(1, 1), vec4<f32>(d11, 0.0, 0.0, 0.0));
        q1 = max(max(d00, d10), max(d01, d11));
        textureStore(level_one, p1, vec4<f32>(q1, 0.0, 0.0, 0.0));
    }
    depth_tile1[local.y][local.x] = q1;
    workgroupBarrier();

    if (local.x & 1u) == 0u && (local.y & 1u) == 0u {
        let q2 = max(
            max(depth_tile1[local.y][local.x], depth_tile1[local.y][local.x + 1u]),
            max(depth_tile1[local.y + 1u][local.x], depth_tile1[local.y + 1u][local.x + 1u]),
        );
        let lx2 = local.x >> 1u;
        let ly2 = local.y >> 1u;
        let p2 = vec2<i32>(wg.xy * 4u + vec2<u32>(lx2, ly2));
        if all(p2 < vec2<i32>(textureDimensions(level_two))) {
            textureStore(level_two, p2, vec4<f32>(q2, 0.0, 0.0, 0.0));
        }
        depth_tile2[ly2][lx2] = q2;
    }
    workgroupBarrier();

    if local.x < 2u && local.y < 2u {
        let sx = local.x * 2u;
        let sy = local.y * 2u;
        let q3 = max(
            max(depth_tile2[sy][sx], depth_tile2[sy][sx + 1u]),
            max(depth_tile2[sy + 1u][sx], depth_tile2[sy + 1u][sx + 1u]),
        );
        let p3 = vec2<i32>(wg.xy * 2u + local.xy);
        if all(p3 < vec2<i32>(textureDimensions(level_three))) {
            textureStore(level_three, p3, vec4<f32>(q3, 0.0, 0.0, 0.0));
        }
    }
}

@group(0) @binding(2) var finer: texture_2d<f32>;
@group(0) @binding(3) var coarser: texture_storage_2d<r32float, write>;

@compute @workgroup_size(8, 8, 1)
fn reduce(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(coarser);
    if any(id.xy >= size) {
        return;
    }
    let source = vec2<i32>(textureDimensions(finer));
    let base = vec2<i32>(id.xy) * 2;
    let extra = vec2<i32>(
        select(1, 2, id.x == size.x - 1u && (source.x & 1) == 1),
        select(1, 2, id.y == size.y - 1u && (source.y & 1) == 1),
    );
    var nearest = 0.0;
    for (var y = 0; y <= extra.y; y += 1) {
        for (var x = 0; x <= extra.x; x += 1) {
            let texel = min(base + vec2<i32>(x, y), source - vec2<i32>(1));
            nearest = max(nearest, textureLoad(finer, texel, 0).r);
        }
    }
    textureStore(coarser, vec2<i32>(id.xy), vec4<f32>(nearest, 0.0, 0.0, 0.0));
}
