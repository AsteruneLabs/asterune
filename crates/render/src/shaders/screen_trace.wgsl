@group(0) @binding(39) var t_screen_depth: texture_2d<f32>;
@group(0) @binding(40) var t_screen_light: texture_2d<f32>;

// Must match `render/post/screen_space.rs`.
const SCREEN_DEPTH: u32 = 1u;
const SCREEN_OCCLUSION: u32 = 2u;
const SCREEN_INDIRECT: u32 = 4u;
const SCREEN_CONTACT_SHADOWS: u32 = 8u;
const SCREEN_REFLECTIONS: u32 = 16u;
const FRAME_SOFT_SHADOWS: u32 = 32u;
const FRAME_TRANSMISSION: u32 = 64u;
const FRAME_TRIPLANAR: u32 = 128u;
const FRAME_CLUSTERED_LIGHTS: u32 = 4096u;
const FRAME_SOFT_SUN_SHADOWS: u32 = 16384u;
const SCREEN_PROBES: u32 = 32768u;
const SCREEN_GI: u32 = 65536u;
const FRAME_POINT_SHADOWS: u32 = 131072u;
const FRAME_PROJECTED_SHADOWS: u32 = 262144u;
const FRAME_LIGHT_TREE: u32 = 524288u;

fn screen_has(flag: u32) -> bool {
    return (WORLD_SCREEN_OFF & flag) == 0u && (u32(camera.screen_space.x) & flag) != 0u;
}

fn screen_compiled(flag: u32) -> bool {
    return (WORLD_SCREEN_OFF & flag) == 0u;
}

fn screen_linear_depth(depth: f32) -> f32 {
    return camera.projection.y / max(depth + camera.projection.x, 1e-7);
}

fn screen_uv(ndc: vec2<f32>) -> vec2<f32> {
    let local = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    return camera.viewport.xy + local * camera.viewport.zw;
}

fn screen_ndc(uv: vec2<f32>) -> vec2<f32> {
    let local = (uv - camera.viewport.xy) / max(camera.viewport.zw, vec2<f32>(1e-6));
    return vec2<f32>(local.x * 2.0 - 1.0, 1.0 - local.y * 2.0);
}

fn screen_depth_size() -> vec2<f32> {
    return vec2<f32>(textureDimensions(t_screen_depth));
}

fn screen_depth_texel(texel: vec2<i32>) -> f32 {
    let limit = vec2<i32>(textureDimensions(t_screen_depth)) - vec2<i32>(1);
    return textureLoad(t_screen_depth, clamp(texel, vec2<i32>(0), limit), 0).r;
}

fn screen_depth_nearest(uv: vec2<f32>) -> f32 {
    return screen_depth_texel(vec2<i32>(floor(uv * screen_depth_size())));
}

fn light_grid_origin(depth_size: vec2<i32>) -> vec2<i32> {
    return vec2<i32>(1) - (depth_size & vec2<i32>(1));
}

fn gathered_texel(texel: vec2<i32>, depth_size: vec2<i32>) -> vec2<i32> {
    return 2 * texel + light_grid_origin(depth_size);
}

fn surface_step(before: vec3<f32>, after: vec3<f32>, texel: i32, size: i32) -> vec3<f32> {
    let shorter = dot(abs(after), vec3<f32>(1.0)) < dot(abs(before), vec3<f32>(1.0));
    return select(before, after, texel + 2 < size && (texel < 2 || shorter));
}

fn light_coordinate(pixel: vec2<i32>, depth_size: vec2<i32>) -> vec2<f32> {
    return vec2<f32>(pixel - light_grid_origin(depth_size)) * 0.5;
}

fn screen_light_at(pixel: vec2<i32>) -> vec4<f32> {
    let light_size = vec2<i32>(textureDimensions(t_screen_light));
    let depth_size = vec2<i32>(textureDimensions(t_screen_depth));
    if all(light_size == depth_size) {
        return textureLoad(t_screen_light, pixel, 0);
    }
    let coordinate = light_coordinate(pixel, depth_size);
    let base = vec2<i32>(floor(coordinate));
    let blend = fract(coordinate);
    let distance = screen_linear_depth(screen_depth_texel(pixel));
    var sum = vec4<f32>(0.0);
    var weight_sum = 0.0;
    var closest = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    var closest_delta = 1e30;
    for (var y = 0; y < 2; y += 1) {
        for (var x = 0; x < 2; x += 1) {
            let texel = clamp(base + vec2<i32>(x, y), vec2<i32>(0), light_size - 1);
            let gathered = gathered_texel(texel, depth_size);
            let delta = abs(screen_linear_depth(screen_depth_texel(gathered)) - distance);
            let value = textureLoad(t_screen_light, texel, 0);
            let bilinear = select(1.0 - blend.x, blend.x, x == 1)
                * select(1.0 - blend.y, blend.y, y == 1);
            let weight = bilinear * max(0.0, 1.0 - delta / max(distance * 0.02, 0.02));
            sum += value * weight;
            weight_sum += weight;
            if delta < closest_delta {
                closest = value;
                closest_delta = delta;
            }
        }
    }
    return select(closest, sum / max(weight_sum, 1e-6), weight_sum > 1e-6);
}

fn screen_depth_bilinear(uv: vec2<f32>) -> f32 {
    let coordinate = uv * screen_depth_size() - vec2<f32>(0.5);
    let base = vec2<i32>(floor(coordinate));
    let blend = coordinate - floor(coordinate);
    let top = mix(
        screen_depth_texel(base),
        screen_depth_texel(base + vec2<i32>(1, 0)),
        blend.x,
    );
    let bottom = mix(
        screen_depth_texel(base + vec2<i32>(0, 1)),
        screen_depth_texel(base + vec2<i32>(1, 1)),
        blend.x,
    );
    return mix(top, bottom, blend.y);
}

fn screen_project(world: vec3<f32>) -> vec3<f32> {
    let clip = camera.view_proj * vec4<f32>(world, 1.0);
    return clip.xyz / max(abs(clip.w), 1e-6) * sign(clip.w);
}

const NOISE_CYCLE: u32 = 8u;

fn screen_noise(pixel: vec2<f32>, frame: u32) -> f32 {
    let spatial = fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
    return fract(spatial + f32(frame % NOISE_CYCLE) * 0.61803399);
}

fn hilbert_index(pixel: vec2<u32>) -> u32 {
    var x = pixel.x % 64u;
    var y = pixel.y % 64u;
    var index = 0u;
    for (var level = 32u; level > 0u; level /= 2u) {
        let rx = u32((x & level) > 0u);
        let ry = u32((y & level) > 0u);
        index += level * level * ((3u * rx) ^ ry);
        if ry == 0u {
            if rx == 1u {
                x = 63u - x;
                y = 63u - y;
            }
            let swap = x;
            x = y;
            y = swap;
        }
    }
    return index;
}

fn screen_noise_2d(pixel: vec2<u32>, frame: u32) -> vec2<f32> {
    let spatial = f32(hilbert_index(pixel)) * vec2<f32>(0.75487766, 0.56984029);
    let turn = f32(frame % NOISE_CYCLE) * vec2<f32>(0.41421356, 0.73205081);
    return fract(vec2<f32>(0.5) + spatial + turn);
}


struct ScreenRay {
    start: vec3<f32>,
    end: vec3<f32>,
}

struct ScreenMarch {
    ray: ScreenRay,
    linear_steps: u32,
    bisection_steps: u32,
    use_secant: bool,
    jitter: f32,
    thickness: f32,
    march_behind_surfaces: bool,
}

struct ScreenHit {
    hit: bool,
    t: f32,
    uv: vec2<f32>,
    penetration: f32,
}

struct ScreenDistance {
    distance: f32,
    valid: bool,
    penetration: f32,
}

fn screen_distance(point: vec3<f32>, thickness: f32, behind: bool) -> ScreenDistance {
    let uv = screen_uv(point.xy);
    let ray_depth = screen_linear_depth(point.z);
    let smooth_depth = screen_linear_depth(screen_depth_bilinear(uv));
    let texel_depth = screen_linear_depth(screen_depth_nearest(uv));
    let far_surface = max(smooth_depth, texel_depth);
    let near_surface = min(smooth_depth, texel_depth);
    var result: ScreenDistance;
    result.distance = far_surface * (1.0 + 2e-6) - ray_depth;
    result.penetration = ray_depth - near_surface;
    result.valid = !behind || result.penetration < thickness;
    return result;
}

fn screen_ray(origin: vec3<f32>, destination: vec3<f32>) -> ScreenRay {
    var ray: ScreenRay;
    ray.start = screen_project(origin);
    let end = screen_project(destination);
    var delta = end - ray.start;
    let near_edge = select(vec3<f32>(-1.0, -1.0, 0.0), vec3<f32>(1.0, 1.0, 1.0), delta < vec3<f32>(0.0));
    let to_near = (near_edge - ray.start) / delta;
    ray.start += delta * max(0.0, max(to_near.x, to_near.y));
    delta = end - ray.start;
    let far_edge = select(vec3<f32>(-1.0, -1.0, 0.0), vec3<f32>(1.0, 1.0, 1.0), delta >= vec3<f32>(0.0));
    let to_far = (far_edge - ray.start) / delta;
    let clip = min(min(to_far.x, to_far.y), to_far.z);
    ray.end = ray.start + delta * clamp(clip, 0.0, 1.0);
    return ray;
}

fn screen_ray_toward(origin: vec3<f32>, direction: vec3<f32>) -> ScreenRay {
    var ray: ScreenRay;
    ray.start = screen_project(origin);
    let direction_clip = camera.view_proj * vec4<f32>(direction, 0.0);
    var end = camera.view_proj * vec4<f32>(origin, 1.0) + direction_clip;
    end /= select(-1.0, 1.0, end.w >= 0.0) * max(1e-10, abs(end.w));
    var delta = end.xyz - ray.start;
    let near_edge = select(vec3<f32>(-1.0, -1.0, 0.0), vec3<f32>(1.0, 1.0, 1.0), delta < vec3<f32>(0.0));
    let to_near = (near_edge - ray.start) / delta;
    ray.start += delta * max(0.0, max(to_near.x, to_near.y));
    delta = end.xyz - ray.start;
    let far_edge = select(vec3<f32>(-1.0, -1.0, 0.0), vec3<f32>(1.0, 1.0, 1.0), delta >= vec3<f32>(0.0));
    let to_far = (far_edge - ray.start) / delta;
    ray.end = ray.start + delta * max(min(min(to_far.x, to_far.y), to_far.z), 0.0);
    return ray;
}

fn screen_march(march: ScreenMarch) -> ScreenHit {
    var result = ScreenHit(false, 0.0, vec2<f32>(0.0), 0.0);
    let start = march.ray.start;
    let direction = march.ray.end - march.ray.start;
    let start_uv = screen_uv(start.xy);
    let end_uv = screen_uv(march.ray.end.xy);
    let length_pixels = length((end_uv - start_uv) * screen_depth_size());
    if length_pixels < 0.75 {
        return result;
    }
    let steps = max(2u, min(march.linear_steps, u32(floor(length_pixels))));

    var min_t = 0.0;
    var max_t = 1.0;
    var min_d = ScreenDistance(0.0, false, 0.0);
    var max_d = ScreenDistance(0.0, false, 0.0);
    var crossed = false;
    for (var step = 0u; step < steps; step += 1u) {
        let t = (f32(step) + march.jitter) / f32(steps);
        let candidate = screen_distance(start + direction * t, march.thickness, march.march_behind_surfaces);
        if candidate.distance < 0.0 && candidate.valid {
            max_t = t;
            max_d = candidate;
            crossed = true;
            break;
        }
        min_t = t;
        min_d = candidate;
    }
    if !crossed {
        result.t = min_t;
        result.uv = mix(start_uv, end_uv, min_t);
        return result;
    }
    for (var step = 0u; step < march.bisection_steps; step += 1u) {
        let mid = (min_t + max_t) * 0.5;
        let candidate = screen_distance(start + direction * mid, march.thickness, march.march_behind_surfaces);
        if candidate.distance < 0.0 && candidate.valid {
            max_t = mid;
            max_d = candidate;
        } else {
            min_t = mid;
            min_d = candidate;
        }
    }
    var hit_t = max_t;
    var hit_d = max_d;
    if march.use_secant {
        let total = min_d.distance - max_d.distance;
        let mid = mix(min_t, max_t, min_d.distance / max(total, 1e-6));
        let candidate = screen_distance(start + direction * mid, march.thickness, march.march_behind_surfaces);
        if abs(candidate.distance) < min_d.distance * 0.9 && candidate.valid {
            hit_t = mid;
            hit_d = candidate;
        }
    }
    if hit_d.penetration < march.thickness && hit_d.distance < march.thickness {
        result.hit = true;
        result.t = hit_t;
        result.uv = mix(start_uv, end_uv, hit_t);
        result.penetration = hit_d.penetration / march.thickness;
        return result;
    }
    result.t = min_t;
    result.uv = mix(start_uv, end_uv, min_t);
    return result;
}


fn contact_shadow(world_pos: vec3<f32>, normal: vec3<f32>, to_light: vec3<f32>, reach: f32) -> f32 {
    if !screen_has(SCREEN_CONTACT_SHADOWS) || reach <= 0.0 {
        return 1.0;
    }
    let clip = camera.view_proj * vec4<f32>(world_pos, 1.0);
    let depth_size = screen_depth_size();
    let scale = length(vec3<f32>(camera.view_proj[0].y, camera.view_proj[1].y, camera.view_proj[2].y));
    let pixel = 2.0 * clip.w / max(scale * depth_size.y * camera.viewport.w, 1.0);
    let start = world_pos + normal * min(pixel, 0.02);
    let start_clip = camera.view_proj * vec4<f32>(start, 1.0);
    let light_clip = camera.view_proj * vec4<f32>(to_light, 0.0);
    let toward_eye = -light_clip.w;
    let ray_length = min(reach, max(start_clip.w - camera.projection.y, 0.0) / max(toward_eye, 1e-6));
    let end_clip = start_clip + light_clip * ray_length;
    var ray: ScreenRay;
    ray.start = start_clip.xyz / max(abs(start_clip.w), 1e-6) * sign(start_clip.w);
    let end = end_clip.xyz / max(abs(end_clip.w), 1e-6) * sign(end_clip.w);
    var ray_delta = end - ray.start;
    let near_edge = select(vec3<f32>(-1.0, -1.0, 0.0), vec3<f32>(1.0, 1.0, 1.0), ray_delta < vec3<f32>(0.0));
    let to_near = (near_edge - ray.start) / ray_delta;
    ray.start += ray_delta * max(0.0, max(to_near.x, to_near.y));
    ray_delta = end - ray.start;
    let far_edge = select(vec3<f32>(-1.0, -1.0, 0.0), vec3<f32>(1.0, 1.0, 1.0), ray_delta >= vec3<f32>(0.0));
    let to_far = (far_edge - ray.start) / ray_delta;
    let clip_t = min(min(to_far.x, to_far.y), to_far.z);
    ray.end = ray.start + ray_delta * clamp(clip_t, 0.0, 1.0);

    let start_uv = screen_uv(ray.start.xy);
    let end_uv = screen_uv(ray.end.xy);
    let delta_uv = end_uv - start_uv;
    let pixels = abs(delta_uv) * depth_size;
    let span = max(pixels.x, pixels.y);
    if span < 1.0 {
        return 1.0;
    }

    let steps = min(camera.screen_space.w, floor(span));
    let inv_tail = 1.0 / max(steps - 3.0, 1.0);
    let excess = span - steps;
    let inv_span = 1.0 / span;
    let start_px = start_uv * depth_size;
    let step_px = delta_uv * depth_size * inv_span;
    let step_z = (ray.end.z - ray.start.z) * inv_span;
    let limit = vec2<i32>(depth_size) - vec2<i32>(1);
    let thickness = min(camera.screen_space.z, 6.0 * pixel);
    let step_count = u32(steps);
    for (var step = 0u; step < step_count; step++) {
        let index = f32(step) + 1.0;
        let t = max(index - 3.0, 0.0) * inv_tail;
        let travel = index + excess * t * t;
        let px = start_px + step_px * travel;
        let point_z = ray.start.z + step_z * travel;
        let sample_d = textureLoad(t_screen_depth, clamp(vec2<i32>(floor(px)), vec2<i32>(0), limit), 0).r;
        if sample_d > point_z {
            let depth = screen_linear_depth(point_z);
            let gap = depth - screen_linear_depth(sample_d);
            if gap > 0.0 && gap < thickness {
                let smooth_gap = depth - screen_linear_depth(screen_depth_bilinear(px / depth_size));
                if smooth_gap > 2e-6 * depth {
                    let stride = 1.0 + 2.0 * excess * t * inv_tail;
                    let fade = smoothstep(0.6, 1.0, travel * inv_span);
                    let hit = 1.0 - max(fade, smoothstep(0.4 * thickness, thickness, gap));
                    return 1.0 - hit * min(1.0, 2.0 / stride);
                }
            }
        }
    }
    return 1.0;
}
