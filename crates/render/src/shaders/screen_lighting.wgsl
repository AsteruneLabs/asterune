struct ScreenLightingParams {
    ndc_to_world: mat4x4<f32>,
    history_view_proj: mat4x4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    shape: vec4<f32>,
    gather: vec4<f32>,
    history: vec4<f32>,
}

@group(1) @binding(0) var<uniform> params: ScreenLightingParams;
@group(1) @binding(1) var previous_frame: texture_2d<f32>;
@group(1) @binding(2) var noisy: texture_storage_2d<rgba16float, write>;
@group(1) @binding(3) var edges: texture_storage_2d<r32uint, write>;
@group(1) @binding(4) var raw_light: texture_2d<f32>;
@group(1) @binding(5) var edge_weights: texture_2d<u32>;
@group(1) @binding(6) var light_history: texture_2d<f32>;
@group(1) @binding(7) var light_history_depth: texture_2d<u32>;
@group(1) @binding(8) var accumulated: texture_storage_2d<rgba16float, write>;
@group(1) @binding(9) var accumulated_depth: texture_storage_2d<r32uint, write>;
@group(2) @binding(0) var t_motion: texture_2d<f32>;
@group(2) @binding(1) var t_motion_tiles: texture_2d<f32>;

const HALF_PI: f32 = 1.5707963;
const SECTORS: u32 = 32u;

fn slice_noise(pixel: vec2<u32>) -> vec2<f32> {
    return screen_noise_2d(pixel, u32(params.gather.w));
}

fn fast_acos(value: f32) -> f32 {
    let x = abs(value);
    var result = -0.156583 * x + HALF_PI;
    result *= sqrt(max(1.0 - x, 0.0));
    return select(3.1415927 - result, result, value >= 0.0);
}

fn world_at(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec4<f32>(screen_ndc(uv), depth, 1.0);
    let world = params.ndc_to_world * ndc;
    return world.xyz / world.w;
}

fn depth_at(uv: vec2<f32>) -> f32 {
    return screen_depth_nearest(uv);
}

fn sample_sectors(
    delta: vec3<f32>,
    delta_dir: vec3<f32>,
    view: vec3<f32>,
    side: f32,
    normal_angle: f32,
) -> u32 {
    let back = delta - view * params.shape.w;
    var horizons = vec2<f32>(
        fast_acos(dot(delta_dir, view)),
        fast_acos(dot(normalize(back), view)),
    );
    horizons = clamp(vec2<f32>(side) * -horizons * (1.0 / 3.1415927) + vec2<f32>(normal_angle), vec2<f32>(0.0), vec2<f32>(1.0));
    horizons = select(horizons.xy, horizons.yx, side >= 0.0);
    let start = min(u32(horizons.x * f32(SECTORS)), SECTORS - 1u);
    let span = min(u32(ceil((horizons.y - horizons.x) * f32(SECTORS))), SECTORS - start);
    if span == 0u {
        return 0u;
    }
    return insertBits(0u, 0xffffffffu, start, span);
}

fn compress_indirect(light: vec3<f32>) -> vec3<f32> {
    let kept = max(light, vec3<f32>(0.0));
    let peak = max(kept.r, max(kept.g, kept.b));
    if peak <= 4.0 {
        return kept;
    }
    let excess = peak - 4.0;
    return kept * ((4.0 + 12.0 * excess / (12.0 + excess)) / peak);
}

fn previous_light(world: vec3<f32>, sample_uv: vec2<f32>, prev_size: vec2<f32>, mip: i32) -> vec3<f32> {
    var uv: vec2<f32>;
    if params.history.w > 0.5 {
        uv = sample_uv + params.history.yz * temporal.motion_scale;
    } else {
        let clip = temporal.previous_view_proj * vec4<f32>(world, 1.0);
        if clip.w <= 0.0 {
            return vec3<f32>(0.0);
        }
        uv = screen_uv(clip.xy / clip.w);
    }
    if any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) {
        return vec3<f32>(0.0);
    }
    let limit = vec2<i32>(prev_size) - vec2<i32>(1);
    let base = clamp(vec2<i32>(uv * prev_size), vec2<i32>(0), limit);
    if mip <= 0 {
        return compress_indirect(textureLoad(previous_frame, base, 0).rgb);
    }
    let step = min(1 << u32(mip - 1), 4);
    let c0 = textureLoad(previous_frame, clamp(base + vec2<i32>(-step, -step), vec2<i32>(0), limit), 0).rgb;
    let c1 = textureLoad(previous_frame, clamp(base + vec2<i32>(step, -step), vec2<i32>(0), limit), 0).rgb;
    let c2 = textureLoad(previous_frame, clamp(base + vec2<i32>(-step, step), vec2<i32>(0), limit), 0).rgb;
    let c3 = textureLoad(previous_frame, clamp(base + vec2<i32>(step, step), vec2<i32>(0), limit), 0).rgb;
    return compress_indirect(0.25 * (c0 + c1 + c2 + c3));
}

fn neighbour_edges_from(
    depth_left: f32,
    depth_right: f32,
    depth_top: f32,
    depth_bottom: f32,
    distance_here: f32,
) -> u32 {
    let left = screen_linear_depth(depth_left);
    let right = screen_linear_depth(depth_right);
    let top = screen_linear_depth(depth_top);
    let bottom = screen_linear_depth(depth_bottom);
    var edge = vec4<f32>(left, right, top, bottom) - distance_here;
    let slope_x = (edge.y - edge.x) * 0.5;
    let slope_y = (edge.w - edge.z) * 0.5;
    let adjusted = edge + vec4<f32>(slope_x, -slope_x, slope_y, -slope_y);
    edge = min(abs(edge), abs(adjusted));
    let scale = distance_here * 0.011;
    edge = clamp(vec4<f32>(1.25) - edge / max(scale, 1e-4), vec4<f32>(0.0), vec4<f32>(1.0));
    return pack4x8unorm(edge);
}

var<workgroup> gather_ray_00: vec3<f32>;
var<workgroup> gather_ray_dx: vec3<f32>;
var<workgroup> gather_ray_dy: vec3<f32>;

@compute @workgroup_size(8, 8, 1)
fn gather(
    @builtin(local_invocation_index) index: u32,
    @builtin(global_invocation_id) id: vec3<u32>,
) {
    let eye = camera.camera_pos.xyz;
    if index == 0u {
        let d1 = camera.projection.y - camera.projection.x;
        let r00 = world_at(vec2<f32>(0.0, 0.0), d1) - eye;
        gather_ray_00 = r00;
        gather_ray_dx = world_at(vec2<f32>(1.0, 0.0), d1) - eye - r00;
        gather_ray_dy = world_at(vec2<f32>(0.0, 1.0), d1) - eye - r00;
    }
    workgroupBarrier();
    let size = textureDimensions(noisy);
    let depth_size = textureDimensions(t_screen_depth);
    if any(id.xy >= size) {
        return;
    }
    let output_pixel = vec2<i32>(id.xy);
    let pixel = gathered_texel(vec2<i32>(id.xy), vec2<i32>(depth_size));
    let uv = (vec2<f32>(pixel) + 0.5) / vec2<f32>(depth_size);
    let stride = vec2<i32>(2);
    let depth = screen_depth_texel(pixel);
    let distance_here = screen_linear_depth(depth);
    let local = (uv - camera.viewport.xy) / max(camera.viewport.zw, vec2<f32>(1e-6));
    if depth <= 0.0 || depth >= 1.0 || any(local < vec2<f32>(0.0)) || any(local > vec2<f32>(1.0)) {
        textureStore(edges, output_pixel, vec4<u32>(0u));
        textureStore(noisy, output_pixel, vec4<f32>(0.0, 0.0, 0.0, 1.0));
        return;
    }
    let depth_left = screen_depth_texel(pixel + vec2<i32>(-stride.x, 0));
    let depth_right = screen_depth_texel(pixel + vec2<i32>(stride.x, 0));
    let depth_top = screen_depth_texel(pixel + vec2<i32>(0, -stride.y));
    let depth_bottom = screen_depth_texel(pixel + vec2<i32>(0, stride.y));
    textureStore(
        edges,
        output_pixel,
        vec4<u32>(neighbour_edges_from(depth_left, depth_right, depth_top, depth_bottom, distance_here), 0u, 0u, 0u),
    );
    let ray_00 = gather_ray_00;
    let ray_dx = gather_ray_dx;
    let ray_dy = gather_ray_dy;
    let pos_rel = (ray_00 + ray_dx * uv.x + ray_dy * uv.y) * distance_here;
    let view = normalize(-pos_rel);
    let texel = vec2<f32>(stride) / vec2<f32>(depth_size);
    let right_rel = (ray_00 + ray_dx * (uv.x + texel.x) + ray_dy * uv.y) * screen_linear_depth(depth_right);
    let left_rel = (ray_00 + ray_dx * (uv.x - texel.x) + ray_dy * uv.y) * screen_linear_depth(depth_left);
    let down_rel = (ray_00 + ray_dx * uv.x + ray_dy * (uv.y + texel.y)) * screen_linear_depth(depth_bottom);
    let up_rel = (ray_00 + ray_dx * uv.x + ray_dy * (uv.y - texel.y)) * screen_linear_depth(depth_top);
    let dx = surface_step(pos_rel - left_rel, right_rel - pos_rel, pixel.x, i32(depth_size.x));
    let dy = surface_step(pos_rel - up_rel, down_rel - pos_rel, pixel.y, i32(depth_size.y));
    var normal = normalize(cross(dy, dx));
    if dot(normal, view) < 0.0 {
        normal = -normal;
    }
    let origin_rel = pos_rel + view * (0.01 + distance_here * 1e-3);

    let slices = max(u32(params.shape.x), 1u);
    let steps = max(u32(params.shape.y), 1u);
    let radius = params.shape.z;
    let radius_sq = radius * radius;
    let reach = 0.5 * radius * vec2<f32>(params.right.w, params.up.w) / max(distance_here, 1e-3)
        * camera.viewport.zw;
    let gathers = params.gather.x > 0.5 && params.gather.y > 0.5;
    let noise = slice_noise(id.xy);
    let prev_size = vec2<f32>(textureDimensions(previous_frame));
    let f_depth_size = vec2<f32>(depth_size);
    let max_mip = i32(textureNumLevels(t_screen_depth)) - 1;

    var occluded = 0u;
    var light = vec3<f32>(0.0);
    for (var slice = 0u; slice < slices; slice += 1u) {
        let phi = (3.1415927 / f32(slices)) * (f32(slice) + noise.x);
        let omega = vec2<f32>(cos(phi), sin(phi));
        let direction = params.right.xyz * omega.x + params.up.xyz * omega.y;
        let orthographic = direction - dot(direction, view) * view;
        let axis = cross(direction, view);
        let projected_normal = normal - axis * dot(normal, axis);
        let projected_length = max(length(projected_normal), 1e-4);
        let sign_normal = sign(dot(orthographic, projected_normal));
        let cos_normal = clamp(dot(projected_normal, view) / projected_length, 0.0, 1.0);
        let normal_angle = (HALF_PI - sign_normal * fast_acos(cos_normal)) * (1.0 / 3.1415927);
        let step_uv = vec2<f32>(omega.x, -omega.y) * reach;
        let step_px_full = length(step_uv * f_depth_size);
        var bitmask = 0u;
        for (var step = 0u; step < steps; step += 1u) {
            var jitter = (f32(slice) + f32(step) * f32(steps)) * 0.618034;
            jitter = fract(noise.y + jitter);
            var s = (f32(step) + jitter) / f32(steps);
            s *= s;
            let mip = clamp(i32(log2(max(step_px_full * s * 0.0625, 1.0))), 0, max_mip);
            let mip_size = vec2<i32>(max(depth_size >> vec2<u32>(u32(mip)), vec2<u32>(1u)));
            let f_mip_size = vec2<f32>(mip_size);
            let offset_uv = step_uv * s;
            for (var side_index = 0u; side_index < 2u; side_index += 1u) {
                let side = select(-1.0, 1.0, side_index == 1u);
                let raw_uv = uv + offset_uv * side;
                if any(raw_uv < vec2<f32>(0.0)) || any(raw_uv >= vec2<f32>(1.0)) {
                    continue;
                }
                let sample_texel = clamp(vec2<i32>(raw_uv * f_mip_size), vec2<i32>(0), mip_size - 1);
                let sample_uv = (vec2<f32>(sample_texel) + 0.5) / f_mip_size;
                let sample_depth = textureLoad(t_screen_depth, sample_texel, mip).r;
                if sample_depth <= 0.0 {
                    continue;
                }
                let sample_rel = (ray_00 + ray_dx * sample_uv.x + ray_dy * sample_uv.y)
                    * screen_linear_depth(sample_depth);
                let delta = sample_rel - origin_rel;
                let dist_sq = dot(delta, delta);
                if dist_sq > radius_sq || dist_sq <= 1e-12 {
                    continue;
                }
                let delta_dir = delta * inverseSqrt(dist_sq);
                let bits = sample_sectors(delta, delta_dir, view, -side, normal_angle);
                let newly = bits & ~bitmask;
                if gathers && newly != 0u {
                    let arriving = max(dot(normal, delta_dir), 0.0);
                    if arriving > 0.0 {
                        light += previous_light(eye + sample_rel, sample_uv, prev_size, mip)
                            * (f32(countOneBits(newly)) / f32(SECTORS))
                            * arriving * HALF_PI;
                    }
                }
                bitmask |= bits;
            }
        }
        occluded += countOneBits(bitmask);
    }
    let visibility = clamp(pow(1.0 - f32(occluded) / f32(slices * SECTORS), 1.5), 0.03, 1.0);
    let indirect = light / f32(slices) * params.gather.z;
    textureStore(noisy, output_pixel, vec4<f32>(indirect, visibility));
}

const HISTORY_FRAMES: f32 = 16.0;
const HISTORY_DEPTH_TOLERANCE: f32 = 0.03;
const HISTORY_CLIP_DEVIATIONS: f32 = 1.5;
const MOVING_HISTORY_FRAMES: f32 = 2.0;

fn moving_nearby(center: vec2<i32>, own: vec2<f32>, size: vec2<f32>) -> bool {
    let tiles_last = vec2<i32>(textureDimensions(t_motion_tiles)) - 1;
    let tile = center >> vec2<u32>(5u);
    let thresh = vec2<f32>(0.5) / size;
    let c = textureLoad(t_motion_tiles, clamp(tile, vec2<i32>(0), tiles_last), 0);
    if c.x <= c.z && (any(abs(c.xy - own) > thresh) || any(abs(c.zw - own) > thresh)) {
        return true;
    }
    for (var dy = -1; dy <= 1; dy += 1) {
        for (var dx = -1; dx <= 1; dx += 1) {
            if dx == 0 && dy == 0 {
                continue;
            }
            let t = clamp(tile + vec2<i32>(dx, dy), vec2<i32>(0), tiles_last);
            let m = textureLoad(t_motion_tiles, t, 0);
            if m.x <= m.z && (any(abs(m.xy - own) > thresh) || any(abs(m.zw - own) > thresh)) {
                return true;
            }
        }
    }
    return false;
}

const HISTORY_DEPTH_LIMIT: f32 = 65000.0;

const ACC_TILE: u32 = 8u;
const ACC_APRON: u32 = 10u;
var<workgroup> acc_tile_active: atomic<u32>;
var<workgroup> tile_raw: array<vec4<f32>, 100>;
var<workgroup> tile_edges: array<vec4<f32>, 100>;
var<workgroup> acc_motion_tiles: array<vec4<f32>, 9>;

fn moving_nearby_wg(own: vec2<f32>, size: vec2<f32>) -> bool {
    let thresh = vec2<f32>(0.5) / size;
    let c = acc_motion_tiles[4];
    if c.x <= c.z && (any(abs(c.xy - own) > thresh) || any(abs(c.zw - own) > thresh)) {
        return true;
    }
    for (var i = 0u; i < 9u; i += 1u) {
        if i == 4u {
            continue;
        }
        let m = acc_motion_tiles[i];
        if m.x <= m.z && (any(abs(m.xy - own) > thresh) || any(abs(m.zw - own) > thresh)) {
            return true;
        }
    }
    return false;
}

fn acc_slot(cell: vec2<i32>) -> i32 {
    return cell.y * i32(ACC_APRON) + cell.x;
}

@compute @workgroup_size(8, 8, 1)
fn accumulate(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
    @builtin(global_invocation_id) id: vec3<u32>,
) {
    let size = textureDimensions(accumulated);
    let depth_size = textureDimensions(t_screen_depth);
    let in_bounds = all(id.xy < size);
    let texel = vec2<i32>(id.xy);
    var pixel = vec2<i32>(0);
    var depth = 0.0;
    var has_surface = false;
    if in_bounds {
        pixel = gathered_texel(texel, vec2<i32>(depth_size));
        depth = screen_depth_texel(pixel);
        has_surface = depth > 0.0 && depth < 1.0;
    }
    if index == 0u {
        atomicStore(&acc_tile_active, 0u);
    }
    workgroupBarrier();
    if has_surface {
        atomicStore(&acc_tile_active, 1u);
    }
    if workgroupUniformLoad(&acc_tile_active) == 0u {
        if in_bounds {
            textureStore(accumulated, texel, vec4<f32>(0.0, 0.0, 0.0, 1.0));
            textureStore(accumulated_depth, texel, vec4<u32>(0u));
        }
        return;
    }

    let limit = vec2<i32>(size) - vec2<i32>(1);
    let origin = vec2<i32>(group.xy * ACC_TILE) - 1;
    for (var slot = index; slot < ACC_APRON * ACC_APRON; slot += ACC_TILE * ACC_TILE) {
        let at = clamp(origin + vec2<i32>(i32(slot % ACC_APRON), i32(slot / ACC_APRON)), vec2<i32>(0), limit);
        tile_raw[slot] = textureLoad(raw_light, at, 0);
        tile_edges[slot] = unpack4x8unorm(textureLoad(edge_weights, at, 0).r);
    }
    if index < 9u {
        let tiles_last = vec2<i32>(textureDimensions(t_motion_tiles)) - 1;
        let base_tile = vec2<i32>(group.xy >> vec2<u32>(1u));
        let off = vec2<i32>(i32(index % 3u) - 1, i32(index / 3u) - 1);
        acc_motion_tiles[index] = textureLoad(t_motion_tiles, clamp(base_tile + off, vec2<i32>(0), tiles_last), 0);
    }
    workgroupBarrier();

    if !in_bounds {
        return;
    }
    if !has_surface {
        textureStore(accumulated, texel, vec4<f32>(0.0, 0.0, 0.0, 1.0));
        textureStore(accumulated_depth, texel, vec4<u32>(0u));
        return;
    }
    let c = vec2<i32>(local.xy) + 1;
    let s_c = acc_slot(c);
    let s_l = s_c - 1;
    let s_r = s_c + 1;
    let s_t = s_c - i32(ACC_APRON);
    let s_b = s_c + i32(ACC_APRON);
    let s_tl = s_t - 1;
    let s_tr = s_t + 1;
    let s_bl = s_b - 1;
    let s_br = s_b + 1;

    var center_edges = tile_edges[s_c];
    let left_edges = tile_edges[s_l];
    let right_edges = tile_edges[s_r];
    let top_edges = tile_edges[s_t];
    let bottom_edges = tile_edges[s_b];
    center_edges *= vec4<f32>(left_edges.y, right_edges.x, top_edges.w, bottom_edges.z);

    let center_weight = 1.2;
    let left_weight = center_edges.x;
    let right_weight = center_edges.y;
    let top_weight = center_edges.z;
    let bottom_weight = center_edges.w;
    let top_left_weight = 0.425 * (top_weight * top_edges.x + left_weight * left_edges.z);
    let top_right_weight = 0.425 * (top_weight * top_edges.y + right_weight * right_edges.z);
    let bottom_left_weight = 0.425 * (bottom_weight * bottom_edges.x + left_weight * left_edges.w);
    let bottom_right_weight = 0.425 * (bottom_weight * bottom_edges.y + right_weight * right_edges.w);

    let r_c = tile_raw[s_c];
    let r_l = tile_raw[s_l];
    let r_r = tile_raw[s_r];
    let r_t = tile_raw[s_t];
    let r_b = tile_raw[s_b];
    let r_tl = tile_raw[s_tl];
    let r_tr = tile_raw[s_tr];
    let r_bl = tile_raw[s_bl];
    let r_br = tile_raw[s_br];

    let denoised_sum = r_c * center_weight
        + r_l * left_weight + r_r * right_weight
        + r_t * top_weight + r_b * bottom_weight
        + r_tl * top_left_weight + r_tr * top_right_weight
        + r_bl * bottom_left_weight + r_br * bottom_right_weight;
    let total = center_weight + left_weight + right_weight + top_weight + bottom_weight
        + top_left_weight + top_right_weight + bottom_left_weight + bottom_right_weight;
    let current = denoised_sum / total;

    var frames = 1.0;
    var result = current;
    let f_depth_size = vec2<f32>(depth_size);
    let uv = (vec2<f32>(pixel) + 0.5) / f_depth_size;
    let distance_here = screen_linear_depth(depth);
    let camera_still = params.history.w > 0.5;
    var clip_w = distance_here;
    var camera_uv = uv + params.history.yz * temporal.motion_scale;
    if params.history.x > 0.5 && !camera_still {
        let clip = params.history_view_proj * vec4<f32>(world_at(uv, depth), 1.0);
        clip_w = clip.w;
        if clip_w > 0.0 {
            camera_uv = screen_uv(clip.xy / clip_w);
        }
    }
    if params.history.x > 0.5 && clip_w > 0.0 {
        let still_uv = uv + params.history.yz * temporal.motion_scale;
        let camera_pixels = (still_uv - camera_uv) * f_depth_size;
        let motion = textureLoad(t_motion, pixel, 0);
        let pixels = motion.rg * f_depth_size;
        let camera_travel = dot(camera_pixels, camera_pixels);
        let tracked = !camera_still
            && camera_travel > 1.0
            && dot(pixels, pixels) < min(4.0, 0.25 * camera_travel)
            && abs(motion.a - distance_here) < distance_here * HISTORY_DEPTH_TOLERANCE;
        let history_uv = select(camera_uv, still_uv - motion.rg, tracked);
        let expected_depth = select(clip_w, distance_here, tracked);
        let position = vec2<f32>(texel) + (history_uv - uv) * f_depth_size * 0.5;
        let nearest = round(position);
        let dist = abs(position - nearest);
        var history = vec4<f32>(0.0);
        var history_frames = 0.0;
        var weight_sum = 0.0;
        if max(dist.x, dist.y) < 0.005 {
            let tap = vec2<i32>(nearest);
            if all(tap >= vec2<i32>(0)) && all(tap < vec2<i32>(size)) {
                let previous = unpack2x16float(textureLoad(light_history_depth, tap, 0).r);
                if previous.x > 0.0 && abs(previous.x - expected_depth) <= expected_depth * HISTORY_DEPTH_TOLERANCE {
                    history = textureLoad(light_history, tap, 0);
                    history_frames = previous.y;
                    weight_sum = 1.0;
                }
            }
        } else {
            let base = vec2<i32>(floor(position));
            let blend = fract(position);
            for (var y = 0; y < 2; y += 1) {
                for (var x = 0; x < 2; x += 1) {
                    let weight = select(1.0 - blend.x, blend.x, x == 1)
                        * select(1.0 - blend.y, blend.y, y == 1);
                    if weight <= 1e-4 {
                        continue;
                    }
                    let tap = base + vec2<i32>(x, y);
                    if any(tap < vec2<i32>(0)) || any(tap >= vec2<i32>(size)) {
                        continue;
                    }
                    let previous = unpack2x16float(textureLoad(light_history_depth, tap, 0).r);
                    if previous.x <= 0.0 || abs(previous.x - expected_depth) > expected_depth * HISTORY_DEPTH_TOLERANCE {
                        continue;
                    }
                    history += textureLoad(light_history, tap, 0) * weight;
                    history_frames += previous.y * weight;
                    weight_sum += weight;
                }
            }
        }
        if weight_sum > 1e-3 {
            let variance = (center_weight * (r_c - current) * (r_c - current)
                + left_weight * (r_l - current) * (r_l - current)
                + right_weight * (r_r - current) * (r_r - current)
                + top_weight * (r_t - current) * (r_t - current)
                + bottom_weight * (r_b - current) * (r_b - current)
                + top_left_weight * (r_tl - current) * (r_tl - current)
                + top_right_weight * (r_tr - current) * (r_tr - current)
                + bottom_left_weight * (r_bl - current) * (r_bl - current)
                + bottom_right_weight * (r_br - current) * (r_br - current)) / total;
            let nearby_moving = !tracked && moving_nearby_wg(motion.rg, f_depth_size);
            let mean_history_frames = history_frames / weight_sum;
            let settled_still = smoothstep(4.0, 12.0, mean_history_frames)
                * select(1.0, 0.0, nearby_moving)
                * (1.0 - smoothstep(0.1, 0.5, length(position - vec2<f32>(texel))));
            let extent = sqrt(variance) * mix(HISTORY_CLIP_DEVIATIONS, 2.5, settled_still);
            history = clamp(history / weight_sum, current - extent, current + extent);
            let most = select(HISTORY_FRAMES, MOVING_HISTORY_FRAMES, nearby_moving);
            frames = min(mean_history_frames + 1.0, most);
            result = mix(history, current, 1.0 / frames);
        }
    }
    textureStore(accumulated, texel, result);
    let kept = vec2<f32>(min(screen_linear_depth(depth), HISTORY_DEPTH_LIMIT), frames);
    textureStore(accumulated_depth, texel, vec4<u32>(pack2x16float(kept), 0u, 0u, 0u));
}

const DENOISE_TILE: u32 = 8u;
const DENOISE_APRON: u32 = 12u;
const INV_LN2: f32 = 1.44269504;
var<workgroup> dn_tile_active: atomic<u32>;
var<workgroup> dn_depth: array<vec2<f32>, 144>;
var<workgroup> dn_edges: array<u32, 144>;
var<workgroup> dn_light: array<vec4<f32>, 144>;

fn dn_slot(cell: vec2<i32>) -> i32 {
    return cell.y * i32(DENOISE_APRON) + cell.x;
}

@compute @workgroup_size(8, 8, 1)
fn denoise(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
    @builtin(global_invocation_id) id: vec3<u32>,
) {
    let size = textureDimensions(accumulated);
    let in_bounds = all(id.xy < size);
    let texel = vec2<i32>(id.xy);
    var own_state = vec2<f32>(0.0);
    if in_bounds {
        own_state = unpack2x16float(textureLoad(light_history_depth, texel, 0).r);
    }
    if index == 0u {
        atomicStore(&dn_tile_active, 0u);
    }
    workgroupBarrier();
    if own_state.x > 0.0 {
        atomicStore(&dn_tile_active, 1u);
    }
    if workgroupUniformLoad(&dn_tile_active) == 0u {
        if in_bounds {
            textureStore(accumulated, texel, vec4<f32>(0.0, 0.0, 0.0, 1.0));
        }
        return;
    }
    let limit = vec2<i32>(size) - vec2<i32>(1);
    let origin = vec2<i32>(group.xy * DENOISE_TILE) - 2;
    for (var slot = index; slot < DENOISE_APRON * DENOISE_APRON; slot += DENOISE_TILE * DENOISE_TILE) {
        let at = clamp(origin + vec2<i32>(i32(slot % DENOISE_APRON), i32(slot / DENOISE_APRON)), vec2<i32>(0), limit);
        dn_depth[slot] = unpack2x16float(textureLoad(light_history_depth, at, 0).r);
        dn_edges[slot] = textureLoad(edge_weights, at, 0).r;
        dn_light[slot] = textureLoad(raw_light, at, 0);
    }
    workgroupBarrier();

    if !in_bounds {
        return;
    }
    let c = vec2<i32>(local.xy) + 2;
    let sc = dn_slot(c);
    let center = dn_light[sc];
    let state = dn_depth[sc];
    if state.x <= 0.0 {
        textureStore(accumulated, texel, center);
        return;
    }
    let d_l = dn_depth[sc - 1].x;
    let d_r = dn_depth[sc + 1].x;
    let d_t = dn_depth[sc - i32(DENOISE_APRON)].x;
    let d_b = dn_depth[sc + i32(DENOISE_APRON)].x;
    let sx_l = select(1e9, state.x - d_l, d_l > 0.0);
    let sx_r = select(1e9, d_r - state.x, d_r > 0.0);
    let slope_x = select(0.0, select(sx_l, sx_r, abs(sx_r) < abs(sx_l)), min(abs(sx_l), abs(sx_r)) < state.x * 0.05);
    let sy_t = select(1e9, state.x - d_t, d_t > 0.0);
    let sy_b = select(1e9, d_b - state.x, d_b > 0.0);
    let slope_y = select(0.0, select(sy_t, sy_b, abs(sy_b) < abs(sy_t)), min(abs(sy_t), abs(sy_b)) < state.x * 0.05);

    let inv_tol = 1.0 / max(state.x * 0.025, 1e-4);
    let strength = mix(1.0, 0.35, smoothstep(3.0, 12.0, state.y));
    let edges_c = unpack4x8unorm(dn_edges[sc]);

    var sum = center;
    var weight_sum = 1.0;
    for (var dy = -1; dy <= 1; dy += 1) {
        for (var dx = -1; dx <= 1; dx += 1) {
            if dx == 0 && dy == 0 {
                continue;
            }
            let tap = texel + vec2<i32>(dx * 2, dy * 2);
            if any(tap < vec2<i32>(0)) || any(tap > limit) {
                continue;
            }
            let tap_slot = dn_slot(c + vec2<i32>(dx * 2, dy * 2));
            let other_state = dn_depth[tap_slot];
            if other_state.x <= 0.0 {
                continue;
            }
            let mid_edges = unpack4x8unorm(dn_edges[dn_slot(c + vec2<i32>(dx, dy))]);
            var edge_w = 1.0;
            if dx < 0 {
                edge_w *= edges_c.x * mid_edges.x;
            } else if dx > 0 {
                edge_w *= edges_c.y * mid_edges.y;
            }
            if dy < 0 {
                edge_w *= edges_c.z * mid_edges.z;
            } else if dy > 0 {
                edge_w *= edges_c.w * mid_edges.w;
            }
            if edge_w <= 1e-3 {
                continue;
            }
            let expected = state.x + slope_x * f32(dx * 2) + slope_y * f32(dy * 2);
            let off_plane = (other_state.x - expected) * inv_tol;
            let depth_w = exp2(-off_plane * off_plane * INV_LN2);
            let kernel_w = select(0.25, 0.5, dx == 0 || dy == 0);
            let w = strength * kernel_w * edge_w * depth_w;
            if w > 1e-4 {
                sum += dn_light[tap_slot] * w;
                weight_sum += w;
            }
        }
    }
    textureStore(accumulated, texel, sum / weight_sum);
}
