@group(0) @binding(1) var t_depth: texture_depth_2d;
@group(0) @binding(2) var t_motion: texture_2d<f32>;
@group(0) @binding(3) var o_dilated: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var<storage, read_write> previous_distance: array<atomic<u32>>;
@group(0) @binding(5) var<storage, read_write> spread: array<u32>;
@group(0) @binding(6) var<storage, read_write> steady: array<vec4<f32>>;

override HOLDS: bool = true;

const SCATTER_WEIGHT: f32 = 0.2;
const MOVING_MOTION: f32 = 0.05;
const CAMERA_ROUNDING: f32 = 0.02;
const STEADY_NEARER: f32 = 1e-3;

var<workgroup> tile_depth: array<f32, 324>;

fn tile_at(cell: vec2<i32>) -> f32 {
    return tile_depth[cell.y * i32(DILATE_APRON) + cell.x];
}

@compute @workgroup_size(16, 16, 1)
fn cs_dilate(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    let size_i = vec2<i32>(textureDimensions(t_depth));
    let size = vec2<f32>(size_i);
    let bounds = render_bounds(size);
    let pixel = bounds[0] + vec2<i32>(group.xy * DILATE_TILE + local.xy);
    let texel_own = textureLoad(t_motion, min(pixel, bounds[1]), 0);
    let origin = bounds[0] + vec2<i32>(group.xy * DILATE_TILE) - 1;
    for (var slot = index; slot < DILATE_APRON * DILATE_APRON; slot += DILATE_TILE * DILATE_TILE) {
        let at = origin + vec2<i32>(i32(slot % DILATE_APRON), i32(slot / DILATE_APRON));
        tile_depth[slot] = textureLoad(t_depth, clamp(at, bounds[0], bounds[1]), 0);
    }
    workgroupBarrier();

    if any(pixel > bounds[1]) {
        return;
    }
    let centre = vec2<i32>(local.xy) + 1;
    let row0 = (centre.y - 1) * i32(DILATE_APRON) + centre.x;
    let row1 = row0 + i32(DILATE_APRON);
    let row2 = row1 + i32(DILATE_APRON);
    let own = tile_depth[row1];
    let d_tl = tile_depth[row0 - 1];
    let d_u = tile_depth[row0];
    let d_tr = tile_depth[row0 + 1];
    let d_l = tile_depth[row1 - 1];
    let d_r = tile_depth[row1 + 1];
    let d_bl = tile_depth[row2 - 1];
    let d_d = tile_depth[row2];
    let d_br = tile_depth[row2 + 1];

    var nearest_off = vec2<i32>(0, 0);
    var nearest_depth = own;
    var farthest_off = vec2<i32>(0, 0);
    var farthest_depth = own;
    if d_tl > nearest_depth { nearest_depth = d_tl; nearest_off = vec2<i32>(-1, -1); }
    if d_tl < farthest_depth { farthest_depth = d_tl; farthest_off = vec2<i32>(-1, -1); }
    if d_u > nearest_depth { nearest_depth = d_u; nearest_off = vec2<i32>(0, -1); }
    if d_u < farthest_depth { farthest_depth = d_u; farthest_off = vec2<i32>(0, -1); }
    if d_tr > nearest_depth { nearest_depth = d_tr; nearest_off = vec2<i32>(1, -1); }
    if d_tr < farthest_depth { farthest_depth = d_tr; farthest_off = vec2<i32>(1, -1); }
    if d_l > nearest_depth { nearest_depth = d_l; nearest_off = vec2<i32>(-1, 0); }
    if d_l < farthest_depth { farthest_depth = d_l; farthest_off = vec2<i32>(-1, 0); }
    if d_r > nearest_depth { nearest_depth = d_r; nearest_off = vec2<i32>(1, 0); }
    if d_r < farthest_depth { farthest_depth = d_r; farthest_off = vec2<i32>(1, 0); }
    if d_bl > nearest_depth { nearest_depth = d_bl; nearest_off = vec2<i32>(-1, 1); }
    if d_bl < farthest_depth { farthest_depth = d_bl; farthest_off = vec2<i32>(-1, 1); }
    if d_d > nearest_depth { nearest_depth = d_d; nearest_off = vec2<i32>(0, 1); }
    if d_d < farthest_depth { farthest_depth = d_d; farthest_off = vec2<i32>(0, 1); }
    if d_br > nearest_depth { nearest_depth = d_br; nearest_off = vec2<i32>(1, 1); }
    if d_br < farthest_depth { farthest_depth = d_br; farthest_off = vec2<i32>(1, 1); }

    let across = min(abs(d_r - own), abs(own - d_l));
    let down = min(abs(d_d - own), abs(own - d_u));
    let slope = select(0.0, max(across, down) / max(own, 1e-7), own > 0.0);

    var texel = texel_own;
    if any(nearest_off != vec2<i32>(0)) {
        texel = textureLoad(t_motion, clamp(pixel + nearest_off, bounds[0], bounds[1]), 0);
    }
    var motion = texel.rg;
    var previous = texel.b;
    if nearest_depth <= 0.0 {
        if taa.state.y < 0.5 {
            if (taa.epoch.y & 1u) != 0u {
                motion = vec2<f32>(0.0);
            } else {
                motion = camera_motion((vec2<f32>(pixel) + 0.5) / size, 0.0);
            }
        }
        previous = SKY_DISTANCE;
    }
    textureStore(o_dilated, pixel, vec4<f32>(motion, previous, slope));
    var far = SKY_DISTANCE;
    if farthest_depth > 0.0 {
        far = texel_own.a;
        if any(farthest_off != vec2<i32>(0)) {
            far = textureLoad(t_motion, clamp(pixel + farthest_off, bounds[0], bounds[1]), 0).a;
        }
    }
    let near = select(texel.a, SKY_DISTANCE, nearest_depth <= 0.0);
    let entry = pixel.y * size_i.x + pixel.x;
    var moving = false;
    if HOLDS {
        let camera = camera_motion((vec2<f32>(pixel) + 0.5 - taa.jitter.xy) / size, own);
        let strays = length((texel_own.rg - camera) * size);
        moving = own > 0.0 && strays > MOVING_MOTION + CAMERA_ROUNDING * length(camera * size);

        if taa.cycle.w >= -0.5 {
            var range = vec4<f32>(own);
            if taa.cycle.w > 0.5 {
                let kept = steady[entry];
                let nearest_kept = max(kept.y, kept.w);
                let passing = nearest_depth > 0.0 && length(motion * size) > MOVING_MOTION;
                if !passing && !moving && own <= nearest_kept * (1.0 + STEADY_NEARER) {
                    let gathered = vec2<f32>(min(kept.z, own), max(kept.w, own));
                    range = vec4<f32>(kept.xy, gathered);
                    if taa.cycle.w > 1.5 {
                        range = vec4<f32>(kept.zw, own, own);
                    }
                }
            }
            steady[entry] = range;
        }
    }
    spread[entry] = pack_spread(far, near, moving);

    if own <= 0.0 || texel_own.b <= 0.0 {
        return;
    }
    let was = vec2<f32>(pixel) - texel_own.rg * size;
    let base = vec2<i32>(floor(was));
    let f = was - vec2<f32>(base);
    let encoded = encode_distance(texel_own.b);
    let corner_off = vec2<i32>(i32(f.x >= 0.5), i32(f.y >= 0.5));
    let corner_dist = abs(f - vec2<f32>(corner_off));
    if corner_dist.x < SCATTER_WEIGHT && corner_dist.y < SCATTER_WEIGHT {
        let at = base + corner_off;
        if all(at >= bounds[0]) && all(at <= bounds[1]) {
            atomicMax(&previous_distance[at.y * size_i.x + at.x], encoded);
        }
        return;
    }
    for (var corner = 0; corner < 4; corner += 1) {
        let offset = vec2<i32>(corner & 1, corner >> 1u);
        let weight = select(1.0 - f.x, f.x, offset.x == 1) * select(1.0 - f.y, f.y, offset.y == 1);
        let at = base + offset;
        if weight < SCATTER_WEIGHT || any(at < bounds[0]) || any(at > bounds[1]) {
            continue;
        }
        atomicMax(&previous_distance[at.y * size_i.x + at.x], encoded);
    }
}
