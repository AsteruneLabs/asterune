struct ReflectionParams {
    ndc_to_world: mat4x4<f32>,
    history_view_proj: mat4x4<f32>,
    march: vec4<f32>,
    shape: vec4<f32>,
    history: vec4<f32>,
    planar_view_proj: mat4x4<f32>,
    planar_plane: vec4<f32>,
    planar_on: vec4<f32>,
    planar_rect: vec4<f32>,
    trace: vec4<f32>,
    history_ndc_to_world: mat4x4<f32>,
    history_eye: vec4<f32>,
    sampling: vec4<f32>,
    jitter_shift: vec4<f32>,
}

@group(1) @binding(0) var<uniform> params: ReflectionParams;
@group(1) @binding(1) var t_surface: texture_2d<u32>;
@group(1) @binding(2) var t_scene: texture_2d<f32>;
@group(1) @binding(3) var traced: texture_storage_2d<rgba16float, write>;
@group(1) @binding(4) var t_traced: texture_2d<f32>;
@group(1) @binding(5) var t_history: texture_2d<f32>;
@group(1) @binding(6) var t_history_state: texture_2d<f32>;
@group(1) @binding(7) var resolved: texture_storage_2d<rgba16float, write>;
@group(1) @binding(8) var resolved_state: texture_storage_2d<rgba16float, write>;
@group(1) @binding(9) var t_adapted_a: texture_2d<f32>;
@group(1) @binding(10) var t_adapted_b: texture_2d<f32>;
@group(1) @binding(11) var t_planar: texture_2d<f32>;
@group(1) @binding(12) var t_planar_depth: texture_depth_2d;
@group(1) @binding(13) var s_planar: sampler;
@group(1) @binding(15) var traced_ray: texture_storage_2d<rgba32uint, write>;
@group(1) @binding(16) var t_traced_ray: texture_2d<u32>;
@group(1) @binding(17) var aux_out: texture_storage_2d<rgba16float, write>;
@group(1) @binding(18) var t_history_aux: texture_2d<f32>;
@group(1) @binding(19) var fast_out: texture_storage_2d<r32uint, write>;
@group(1) @binding(20) var t_history_fast: texture_2d<u32>;
@group(1) @binding(21) var t_blue_noise: texture_2d<f32>;
@group(1) @binding(22) var reused_out: texture_storage_2d<rg32uint, write>;
@group(1) @binding(23) var t_reused: texture_2d<u32>;
@group(2) @binding(0) var t_reflection_motion: texture_2d<f32>;

struct SurfaceSample {
    normal: vec3<f32>,
    roughness: f32,
    probe_cover: f32,
}

fn octahedral_encode(n: vec3<f32>) -> vec2<f32> {
    let p = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
    let flip = select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));
    let folded = select(p, (1.0 - abs(p.yx)) * flip, n.z < 0.0);
    return folded * 0.5 + 0.5;
}

fn load_surface(pixel: vec2<i32>) -> SurfaceSample {
    let packed = textureLoad(t_surface, pixel, 0);
    return SurfaceSample(
        octahedral_decode(vec2<f32>(packed.xy) / 65535.0),
        f32(packed.z >> 8u) / 255.0,
        f32(packed.z & 255u) / 255.0,
    );
}

const ROUGH: vec2<f32> = vec2<f32>(0.05, 0.30);
const LOBE_TRIM: f32 = 0.85;

fn sample_visible_ggx(view: vec3<f32>, roughness: f32, u: vec2<f32>) -> vec3<f32> {
    let alpha = roughness * roughness;
    let stretched = normalize(vec3<f32>(alpha * view.x, alpha * view.y, view.z));
    let length_squared = stretched.x * stretched.x + stretched.y * stretched.y;
    let t1 = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(-stretched.y, stretched.x, 0.0) * inverseSqrt(length_squared), length_squared > 0.0);
    let t2 = cross(stretched, t1);
    let r = sqrt(u.x * LOBE_TRIM) * smoothstep(ROUGH.x, ROUGH.y, roughness);
    let phi = 6.2831853 * u.y;
    let p1 = r * cos(phi);
    var p2 = r * sin(phi);
    let s = 0.5 * (1.0 + stretched.z);
    p2 = (1.0 - s) * sqrt(max(1.0 - p1 * p1, 0.0)) + s * p2;
    let hemisphere = p1 * t1 + p2 * t2 + sqrt(max(1.0 - p1 * p1 - p2 * p2, 0.0)) * stretched;
    return normalize(vec3<f32>(alpha * hemisphere.x, alpha * hemisphere.y, max(hemisphere.z, 0.0)));
}

fn world_at(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let world = params.ndc_to_world * vec4<f32>(screen_ndc(uv), depth, 1.0);
    return world.xyz / world.w;
}

fn world_at_pixel(pixel: vec2<i32>, size: vec2<u32>) -> vec3<f32> {
    let uv = (vec2<f32>(pixel) + 0.5) / vec2<f32>(size);
    return world_at(uv, screen_depth_texel(pixel));
}

fn depth_normal(pixel: vec2<i32>, size: vec2<u32>) -> vec3<f32> {
    let centre = world_at_pixel(pixel, size);
    let right = world_at_pixel(pixel + vec2<i32>(1, 0), size) - centre;
    let left = centre - world_at_pixel(pixel - vec2<i32>(1, 0), size);
    let down = world_at_pixel(pixel + vec2<i32>(0, 1), size) - centre;
    let up = centre - world_at_pixel(pixel - vec2<i32>(0, 1), size);
    let last = vec2<i32>(size) - vec2<i32>(1);
    let dx = select(
        left, right,
        pixel.x < last.x && (pixel.x <= 0 || dot(right, right) < dot(left, left)),
    );
    let dy = select(
        up, down,
        pixel.y < last.y && (pixel.y <= 0 || dot(down, down) < dot(up, up)),
    );
    var n = normalize(cross(dy, dx));
    if dot(n, camera.camera_pos.xyz - centre) < 0.0 {
        n = -n;
    }
    return n;
}

fn fallback_reflection(
    position: vec3<f32>,
    normal: vec3<f32>,
    direction: vec3<f32>,
    surface: SurfaceSample,
    hit_reach: ptr<function, f32>,
) -> vec4<f32> {
    *hit_reach = MISS_DISTANCE;
    if surface.probe_cover >= 0.999 || params.trace.w < 0.5 {
        return vec4<f32>(0.0);
    }
    let world = world_reflection(position, normal, direction, hit_reach);
    return vec4<f32>(world.rgb, world.a * (1.0 - surface.probe_cover));
}

fn world_reflection(
    position: vec3<f32>,
    normal: vec3<f32>,
    direction: vec3<f32>,
    hit_reach: ptr<function, f32>,
) -> vec4<f32> {
    if !gi_on() {
        return vec4<f32>(0.0);
    }
    let first = gi_cascade_at(0u, position);
    if first >= gi_cascade_count() {
        return vec4<f32>(0.0);
    }
    let voxel = gi_voxel_size(first);
    let start = position + normal * (1.5 * voxel) + direction * (0.5 * voxel);
    let hit = gi_march(start, direction, first, 80.0);
    if !hit.hit {
        return vec4<f32>(0.0);
    }
    let light = gi_hit_light(hit.cascade, hit.position, direction);
    if light.a > 0.5 {
        return vec4<f32>(0.0);
    }
    *hit_reach = min(length(hit.position - position), MISS_DISTANCE);
    return vec4<f32>(min(light.rgb, vec3<f32>(32.0)), 1.0);
}

fn planar_reflection(
    uv: vec2<f32>,
    position: vec3<f32>,
    normal: vec3<f32>,
    direction: vec3<f32>,
    hit_reach: ptr<function, f32>,
) -> vec4<f32> {
    if params.planar_on.x < 0.5 {
        return vec4<f32>(-1.0);
    }
    let plane = params.planar_plane;
    let window_low = screen_uv(vec2<f32>(params.planar_rect.x, params.planar_rect.w));
    let window_high = screen_uv(vec2<f32>(params.planar_rect.z, params.planar_rect.y));
    if any(uv < window_low) || any(uv > window_high) {
        return vec4<f32>(-1.0);
    }
    let eye_distance = distance(camera.camera_pos.xyz, position);
    let off_plane = abs(dot(plane.xyz, position) + plane.w);
    if off_plane > 0.01 + eye_distance * 0.002 || dot(normal, plane.xyz) < 0.9 {
        return vec4<f32>(-1.0);
    }
    let size = vec2<f32>(textureDimensions(t_planar_depth));
    let texel = vec2<i32>(clamp(uv * size, vec2<f32>(0.0), size - vec2<f32>(1.0)));
    let mirrored_depth = textureLoad(t_planar_depth, texel, 0);
    var reach = 1e4;
    if mirrored_depth > 0.0 {
        reach = distance(world_at(uv, mirrored_depth), position);
    }
    let clip = params.planar_view_proj * vec4<f32>(position + direction * reach, 1.0);
    if clip.w <= 0.0 {
        return vec4<f32>(-1.0);
    }
    let landed = screen_uv(clip.xy / clip.w);
    if any(landed < window_low) || any(landed > window_high) {
        return vec4<f32>(-1.0);
    }
    let edge = min(
        min(landed.x - window_low.x, window_high.x - landed.x),
        min(landed.y - window_low.y, window_high.y - landed.y),
    );
    let confidence = smoothstep(0.0, 0.02, edge);
    *hit_reach = min(reach, MISS_DISTANCE);
    let color = textureSampleLevel(t_planar, s_planar, landed, 0.0).rgb;
    return vec4<f32>(min(color, vec3<f32>(32.0)), confidence);
}

const SHARED_PERIOD: u32 = 64u;

fn reflection_noise(texel: vec2<u32>, ray: u32, rays: u32, sparse: bool) -> vec2<f32> {
    var rank = vec2<i32>(texel);
    if sparse {
        rank = vec2<i32>(texel >> vec2<u32>(1u));
        if ray_share() == 2 {
            let sx = i32(texel.x);
            let sy = i32(texel.y);
            rank = vec2<i32>((sx + sy) >> 1u, (sx - sy) >> 1u);
        }
    }
    let tile = textureLoad(t_blue_noise, rank & vec2<i32>(63), 0).rg;
    let period = select(32u, SHARED_PERIOD, sparse);
    let t = f32(u32(params.march.w) & (period - 1u)) + f32(ray) / f32(rays);
    return fract(tile + t * (vec2<f32>(23.0, 19.0) / f32(period)));
}

struct TracedRay {
    normal: vec3<f32>,
    reach: f32,
    offset: vec3<f32>,
    roughness: f32,
}

fn unpack_traced_ray(packed: vec4<u32>) -> TracedRay {
    let xy = unpack2x16float(packed.z);
    let zr = unpack2x16float(packed.w);
    return TracedRay(
        octahedral_decode(unpack2x16unorm(packed.x)),
        bitcast<f32>(packed.y),
        vec3<f32>(xy, zr.x),
        zr.y,
    );
}

fn traced_ray_at(texel: vec2<i32>) -> TracedRay {
    return unpack_traced_ray(textureLoad(t_traced_ray, texel, 0));
}

const MISS_DISTANCE: f32 = 10000.0;

const UNTRACED: vec4<f32> = vec4<f32>(0.0, 0.0, 0.0, -1.0);

const RESTING: f32 = -2.0;

const RESTING_ROUGHNESS: f32 = 0.2;

fn ray_share() -> i32 {
    return i32(params.sampling.y);
}

fn past_lattice(texel: vec2<i32>) -> vec2<i32> {
    let at = texel + vec2<i32>(params.sampling.zw);
    if ray_share() == 2 {
        return vec2<i32>((at.x + at.y) & 1, 0);
    }
    return at & vec2<i32>(1);
}

fn rests(texel: vec2<i32>, roughness: f32) -> bool {
    return ray_share() > 1 && roughness > RESTING_ROUGHNESS && any(past_lattice(texel) != vec2<i32>(0));
}

fn trace_scale() -> i32 {
    return max(i32(params.trace.x), 1);
}

fn traced_source(texel: vec2<i32>) -> vec2<i32> {
    return texel * trace_scale() + vec2<i32>(params.trace.yz);
}

fn lobe_direction(
    view: vec3<f32>,
    normal: vec3<f32>,
    roughness: f32,
    noise: vec2<f32>,
) -> vec3<f32> {
    let mirror = reflect(-view, normal);
    if params.march.z < 0.5 || roughness <= ROUGH.x {
        return mirror;
    }
    let helper = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(normal.y) > 0.9);
    let tangent = normalize(cross(helper, normal));
    let bitangent = cross(normal, tangent);
    let local_view = vec3<f32>(dot(view, tangent), dot(view, bitangent), dot(view, normal));
    let half_vector = sample_visible_ggx(local_view, roughness, noise);
    let local = reflect(-local_view, half_vector);
    if local.z <= 0.0 {
        return mirror;
    }
    return normalize(tangent * local.x + bitangent * local.y + normal * local.z);
}

struct RaySource {
    traced: bool,
    pixel: vec2<i32>,
    uv: vec2<f32>,
    position: vec3<f32>,
    view: vec3<f32>,
    eye_distance: f32,
    surface: SurfaceSample,
    glossy: bool,
    resting: bool,
    frame: u32,
}

fn takes_turns(source: RaySource) -> bool {
    return ray_share() > 1 && source.traced && source.glossy && source.surface.roughness > RESTING_ROUGHNESS;
}

fn ray_source(texel: vec2<i32>, size: vec2<u32>) -> RaySource {
    var source: RaySource;
    source.pixel = min(traced_source(texel), vec2<i32>(size) - vec2<i32>(1));
    let depth = screen_depth_texel(source.pixel);
    if depth <= 0.0 {
        source.traced = false;
        return source;
    }
    let packed = textureLoad(t_surface, source.pixel, 0);
    let roughness = f32(packed.z >> 8u) / 255.0;
    if roughness >= params.shape.x {
        source.traced = false;
        return source;
    }
    source.surface = SurfaceSample(
        octahedral_decode(vec2<f32>(packed.xy) / 65535.0),
        roughness,
        f32(packed.z & 255u) / 255.0,
    );
    source.traced = true;
    source.uv = (vec2<f32>(source.pixel) + 0.5) / vec2<f32>(size);
    source.position = world_at(source.uv, depth);
    let to_eye = camera.camera_pos.xyz - source.position;
    let inv_len = inverseSqrt(max(dot(to_eye, to_eye), 1e-12));
    source.view = to_eye * inv_len;
    source.eye_distance = 1.0 / inv_len;
    source.glossy = params.march.z > 0.5 && roughness > ROUGH.x;
    let scale = u32(trace_scale());
    source.frame = u32(params.march.w) / (scale * scale);
    source.resting = source.glossy && rests(texel, roughness);
    if ray_share() > 1 && roughness > RESTING_ROUGHNESS {
        source.frame /= u32(ray_share());
    }
    return source;
}

fn store_untraced(texel: vec2<i32>) {
    textureStore(traced, texel, UNTRACED);
    textureStore(traced_ray, texel, vec4<u32>(0u, bitcast<u32>(-1.0), 0u, 0u));
}

fn store_resting(texel: vec2<i32>, surface: SurfaceSample, position: vec3<f32>) {
    textureStore(traced, texel, UNTRACED);
    store_traced_ray(texel, surface, RESTING, position);
}

fn held_to_peak(found: vec4<f32>, glossy: bool) -> vec4<f32> {
    let value = vec4<f32>(found.rgb * found.a, found.a);
    if glossy {
        return glossy_ray(value, trace_exposure());
    }
    return value;
}

fn store_traced_light(texel: vec2<i32>, value: vec4<f32>) {
    textureStore(traced, texel, vec4<f32>(value.rgb / max(value.a, 1e-6), value.a));
}

fn store_traced_ray(texel: vec2<i32>, surface: SurfaceSample, reach: f32, position: vec3<f32>) {
    let offset = clamp(position - camera.camera_pos.xyz, vec3<f32>(-HISTORY_DEPTH_LIMIT), vec3<f32>(HISTORY_DEPTH_LIMIT));
    textureStore(
        traced_ray,
        texel,
        vec4<u32>(
            pack2x16unorm(octahedral_encode(surface.normal)),
            bitcast<u32>(min(reach, MISS_DISTANCE)),
            pack2x16float(offset.xy),
            pack2x16float(vec2<f32>(offset.z, surface.roughness)),
        ),
    );
}

@compute @workgroup_size(8, 8, 1)
fn trace(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<u32>(textureDimensions(t_screen_depth));
    if any(id.xy * u32(trace_scale()) >= size) {
        return;
    }
    let texel = vec2<i32>(id.xy);
    let source = ray_source(texel, size);
    if !source.traced {
        store_untraced(texel);
        return;
    }
    if source.resting {
        store_resting(texel, source.surface, source.position);
        return;
    }
    let surface = source.surface;
    let eye_distance = source.eye_distance;
    let rays = select(1u, u32(params.sampling.x), source.glossy);
    let sparse = takes_turns(source);
    var light = vec4<f32>(0.0);
    var nearness = 0.0;
    for (var ray = 0u; ray < rays; ray += 1u) {
        let noise = reflection_noise(vec2<u32>(texel), ray, rays, sparse);
        let direction = lobe_direction(source.view, surface.normal, surface.roughness, noise);
        var reach = MISS_DISTANCE;
        let found = trace_ray(source.pixel, source.uv, source.position, source.view, surface, direction, size, source.frame, &reach);
        light += held_to_peak(found, source.glossy);
        nearness += eye_distance / (eye_distance + reach);
    }
    let count = f32(rays);
    store_traced_light(texel, light / count);
    let reach = eye_distance * count / max(nearness, 1e-6) - eye_distance;
    store_traced_ray(texel, surface, reach, source.position);
}

fn trace_ray(
    pixel: vec2<i32>,
    uv: vec2<f32>,
    position: vec3<f32>,
    view: vec3<f32>,
    surface: SurfaceSample,
    direction: vec3<f32>,
    size: vec2<u32>,
    frame: u32,
    hit_reach: ptr<function, f32>,
) -> vec4<f32> {
    let normal = surface.normal;
    let planar = planar_reflection(uv, position, normal, direction, hit_reach);
    if planar.a >= 0.0 {
        return planar;
    }

    let distance_to_eye = distance(camera.camera_pos.xyz, position);
    let ray_traced = traced_reflection(position, normal, direction, reflect(-view, normal), surface.roughness, distance_to_eye, size, hit_reach);
    if RAY_TRACED_REFLECTIONS || ray_traced.a >= 0.0 {
        return ray_traced;
    }
    var march: ScreenMarch;
    march.ray = screen_ray_toward(position + normal * (0.02 + distance_to_eye * 0.002), direction);
    march.linear_steps = u32(params.march.x);
    march.bisection_steps = u32(params.march.y);
    march.use_secant = true;
    march.jitter = screen_noise(vec2<f32>(pixel), frame);
    march.thickness = params.shape.z + distance_to_eye * params.shape.w;
    let toward_eye = smoothstep(0.1, 0.5, dot(direction, view));
    march.march_behind_surfaces = false;
    let hit = screen_march(march);
    if !hit.hit {
        return fallback_reflection(position, normal, direction, surface, hit_reach);
    }
    let hit_pixel = vec2<i32>(hit.uv * vec2<f32>(size));
    let hit_normal = depth_normal(hit_pixel, size);
    let facing_away = smoothstep(-0.02, 0.06, dot(hit_normal, direction));
    if facing_away * toward_eye > 0.5 {
        return fallback_reflection(position, normal, direction, surface, hit_reach);
    }
    let from_behind = smoothstep(0.2, 1.0, dot(hit_normal, direction));
    let local_uv = (hit.uv - camera.viewport.xy) / max(camera.viewport.zw, vec2<f32>(1e-6));
    let edge = min(min(local_uv.x, 1.0 - local_uv.x), min(local_uv.y, 1.0 - local_uv.y));
    let confidence = smoothstep(0.0, 0.08, edge)
        * (1.0 - 0.35 * from_behind);
    let color = textureLoad(t_scene, hit_pixel, 0).rgb;
    let hit_distance = min(length(world_at(hit.uv, screen_depth_texel(hit_pixel)) - position), MISS_DISTANCE);
    var found = vec4<f32>(min(color, vec3<f32>(32.0)), confidence);
    let band = mix(REFLECTION_TOWARD_EYE, REFLECTION_TOWARD_EYE_PROBED, surface.probe_cover);
    let facing_eye = smoothstep(band.x, band.y, dot(direction, view));
    *hit_reach = hit_distance;
    if facing_eye > 0.0 {
        var behind = MISS_DISTANCE;
        found = mix(found, fallback_reflection(position, normal, direction, surface, &behind), facing_eye);
        if facing_eye > 0.5 {
            *hit_reach = behind;
        }
    }
    return found;
}

const REFLECTION_TOWARD_EYE: vec2<f32> = vec2<f32>(0.35, 0.65);
const REFLECTION_TOWARD_EYE_PROBED: vec2<f32> = vec2<f32>(0.0, 0.25);

const GLOSSY_PEAK: f32 = 16.0;

const STILL_FRAMES: vec2<f32> = vec2<f32>(24.0, 32.0);
const MOVING_FRAMES: vec2<f32> = vec2<f32>(1.0, 6.0);
const HISTORY_MOTION: vec2<f32> = vec2<f32>(0.05, 0.5);
const HISTORY_DEPTH_TOLERANCE: f32 = 0.03;
const STATS_FRAMES: f32 = 16.0;
const PARALLAX_SHARE: f32 = 1.0;
const FAST_FRAMES: f32 = 2.0;
const ANTILAG_DEVIATIONS: f32 = 2.0;
const ANTILAG_FLOOR: f32 = 0.05;
const VIRTUAL_ROUGHNESS: f32 = 0.15;
const VIRTUAL_PLANE: f32 = 0.02;
const VIRTUAL_REACH: f32 = 0.3;
const SLIDE_LIFT: f32 = 0.002;
const SLIDE_FACING: f32 = 1e-5;
const VIRTUAL_CURVE: vec2<f32> = vec2<f32>(1.0, 4.0);
const REACH_FRAMES: f32 = 8.0;
const REUSE_PLANE: f32 = 0.01;
const HISTORY_DEPTH_LIMIT: f32 = 65000.0;
const BRIGHTNESS_LIMIT: f32 = 200.0;
const FIREFLY_RELATIVE: f32 = 1.5;
const FIREFLY_DEVIATIONS: f32 = 3.0;
const FIREFLY_SHORT: f32 = 6.0;
const FIREFLY_FLOOR: f32 = 1e-3;
const FIREFLY_SETTLED: vec2<f32> = vec2<f32>(8.0, 16.0);
const FIREFLY_STILL: vec2<f32> = vec2<f32>(0.05, 0.25);

fn reflection_lobe_sharpness(roughness: f32) -> f32 {
    let alpha = max(roughness * roughness, 0.01);
    return 4.0 / (alpha * alpha);
}

fn reflection_normal_weight(centre: vec3<f32>, other: vec3<f32>, sharpness: f32) -> f32 {
    return exp(-sharpness * max(1.0 - dot(centre, other), 0.0));
}

fn traced_texel(texel: vec2<i32>) -> vec4<f32> {
    let limit = vec2<i32>(textureDimensions(t_traced)) - vec2<i32>(1);
    let sample = textureLoad(t_traced, clamp(texel, vec2<i32>(0), limit), 0);
    if sample.a < 0.0 {
        return UNTRACED;
    }
    return vec4<f32>(sample.rgb * sample.a, sample.a);
}

const UPSAMPLE_DEPTH: f32 = 0.05;

fn brightness(value: vec4<f32>) -> f32 {
    return min(dot(value.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)), BRIGHTNESS_LIMIT);
}

fn view_exposure() -> f32 {
    var adapted = textureLoad(t_adapted_a, vec2<i32>(0), 0).r;
    if params.history.w > 0.5 {
        adapted = textureLoad(t_adapted_b, vec2<i32>(0), 0).r;
    }
    return exposure_with(adapted);
}

fn trace_exposure() -> f32 {
    return exposure_with(textureLoad(t_adapted_a, vec2<i32>(0), 0).r);
}

fn exposure_with(adapted: f32) -> f32 {
    var exposure = params.history.y;
    if params.history.z > 0.5 {
        exposure *= exp2(adapted);
    }
    return clamp(exposure, 1e-6, 1e6);
}

fn glossy_ray(value: vec4<f32>, exposure: f32) -> vec4<f32> {
    let peak = GLOSSY_PEAK / max(exposure, 1e-6) * max(value.a, 0.0);
    let luma = dot(value.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    return vec4<f32>(value.rgb * min(1.0, peak / max(luma, 1e-6)), value.a);
}

fn surface_curvature(pixel: vec2<i32>, position: vec3<f32>, normal: vec3<f32>, size: vec2<u32>) -> f32 {
    var total = 0.0;
    var count = 0.0;
    for (var axis = 0; axis < 2; axis += 1) {
        let step = select(vec2<i32>(0, 1), vec2<i32>(1, 0), axis == 0);
        let a = pixel + step;
        let b = pixel - step;
        if any(b < vec2<i32>(0)) || any(a >= vec2<i32>(size)) {
            continue;
        }
        let sa = load_surface(a);
        let sb = load_surface(b);
        if sa.roughness >= params.shape.x || sb.roughness >= params.shape.x {
            continue;
        }
        let pa = world_at_pixel(a, size);
        let pb = world_at_pixel(b, size);
        let across = pa - pb;
        let span = dot(across, across);
        let reach = sqrt(span);
        if abs(dot(normal, pa - position)) > 0.5 * reach || abs(dot(normal, pb - position)) > 0.5 * reach {
            continue;
        }
        total += dot(sa.normal - sb.normal, across) / max(span, 1e-10);
        count += 1.0;
    }
    return total / max(count, 1.0);
}

fn dominant_factor(n_v: f32, roughness: f32) -> f32 {
    let a = 0.298475 * log(max(39.4115 - 39.0029 * roughness, 1e-4));
    return clamp(pow(clamp(1.0 - n_v, 0.0, 1.0), 10.8649) * (1.0 - a) + a, 0.0, 1.0);
}

fn ycocg(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        0.25 * c.r + 0.5 * c.g + 0.25 * c.b,
        0.5 * c.r - 0.5 * c.b,
        -0.25 * c.r + 0.5 * c.g - 0.25 * c.b,
    );
}

fn from_ycocg(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(c.x + c.y - c.z, c.x + c.z, c.x - c.y - c.z);
}

fn history_world(tap: vec2<i32>, linear: f32, size: vec2<u32>) -> vec3<f32> {
    return history_world_at((vec2<f32>(tap) + 0.5) / vec2<f32>(size), linear);
}

fn history_world_at(uv: vec2<f32>, linear: f32) -> vec3<f32> {
    let depth = camera.projection.y / max(linear, 1e-6) - camera.projection.x;
    let world = params.history_ndc_to_world * vec4<f32>(screen_ndc(uv), depth, 1.0);
    return world.xyz / world.w;
}

struct HistorySample {
    history: vec4<f32>,
    state: vec4<f32>,
    fast: vec4<f32>,
    aux: vec4<f32>,
    lagged: f32,
    weight: f32,
}

fn pack_fast(v: vec4<f32>) -> u32 {
    let c = clamp(v.rgb, vec3<f32>(0.0), vec3<f32>(65024.0));
    let peak = max(c.r, max(c.g, c.b));
    let exp_unbiased = max(i32(bitcast<u32>(peak) >> 23u) - 126, -15);
    let exp_biased = u32(clamp(exp_unbiased + 15, 0, 31));
    let scale = bitcast<f32>((149u - exp_biased) << 23u);
    let q = min(vec3<u32>(round(c * scale)), vec3<u32>(127u));
    let qa = u32(round(saturate(v.a) * 63.0));
    return q.r | (q.g << 7u) | (q.b << 14u) | (exp_biased << 21u) | (qa << 26u);
}

fn unpack_fast(p: u32) -> vec4<f32> {
    let exp_biased = (p >> 21u) & 31u;
    let inv_scale = bitcast<f32>((105u + exp_biased) << 23u);
    let rgb = vec3<f32>(f32(p & 127u), f32((p >> 7u) & 127u), f32((p >> 14u) & 127u)) * inv_scale;
    return vec4<f32>(rgb, f32(p >> 26u) / 63.0);
}

fn load_history_fast(tap: vec2<i32>) -> vec4<f32> {
    return unpack_fast(textureLoad(t_history_fast, tap, 0).r);
}

fn outer_history_tap(
    tap: vec2<i32>,
    fallback: vec4<f32>,
    size: vec2<u32>,
    ref_depth: f32,
    is_virtual: bool,
) -> vec4<f32> {
    if any(tap < vec2<i32>(0)) || any(tap >= vec2<i32>(size)) {
        return fallback;
    }
    let state = textureLoad(t_history_state, tap, 0).xy;
    if state.x <= 0.0 || state.y == 0.0 {
        return fallback;
    }
    let tol = select(HISTORY_DEPTH_TOLERANCE, 2.0 * HISTORY_DEPTH_TOLERANCE, is_virtual);
    if abs(state.x - ref_depth) > ref_depth * tol {
        return fallback;
    }
    return textureLoad(t_history, tap, 0);
}

fn history_at(
    at: vec2<f32>,
    size: vec2<u32>,
    expected: f32,
    position: vec3<f32>,
    normal: vec3<f32>,
    roughness: f32,
    reach: f32,
    eye_distance: f32,
    is_virtual: bool,
) -> HistorySample {
    var out = HistorySample(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), 0.0, 0.0);
    if !is_virtual {
        let nearest = round(at);
        let dist = abs(at - nearest);
        if max(dist.x, dist.y) < 0.005 {
            let tap = vec2<i32>(nearest);
            if all(tap >= vec2<i32>(0)) && all(tap < vec2<i32>(size)) {
                let previous = textureLoad(t_history_state, tap, 0);
                if previous.x > 0.0 && previous.y != 0.0
                    && abs(previous.x - expected) <= expected * HISTORY_DEPTH_TOLERANCE
                {
                    let aux = textureLoad(t_history_aux, tap, 0);
                    let other = octahedral_decode(aux.xy);
                    let tolerance = clamp(roughness * roughness, 0.005, 0.06);
                    let valid = lobe_overlap(roughness, aux.w)
                        * smoothstep(1.0 - tolerance, 1.0 - 0.1 * tolerance, dot(normal, other));
                    if valid > 1e-4 {
                        out.history = textureLoad(t_history, tap, 0);
                        out.state = vec4<f32>(previous.x, abs(previous.y), previous.zw);
                        out.fast = load_history_fast(tap);
                        out.aux = aux;
                        out.lagged = select(0.0, 1.0, previous.y < 0.0);
                        out.weight = valid;
                    }
                }
            }
            return out;
        }
    }
    let base = vec2<i32>(floor(at));
    let blend = fract(at);
    let lobe = reflection_lobe_sharpness(max(roughness, 0.1));
    var inner = array<vec4<f32>, 4>();
    var c_min = vec4<f32>(1e9);
    var c_max = vec4<f32>(-1e9);
    var valid_count = 0u;
    let cubic_share = 1.0 - smoothstep(0.28, 0.45, roughness);
    let cubic = cubic_share > 0.0 && blend.x * (1.0 - blend.x) + blend.y * (1.0 - blend.y) > 0.01;
    for (var y = 0; y < 2; y += 1) {
        for (var x = 0; x < 2; x += 1) {
            let bilinear = select(1.0 - blend.x, blend.x, x == 1)
                * select(1.0 - blend.y, blend.y, y == 1);
            if bilinear <= 1e-4 && !cubic {
                continue;
            }
            let tap = base + vec2<i32>(x, y);
            if any(tap < vec2<i32>(0)) || any(tap >= vec2<i32>(size)) {
                continue;
            }
            let previous = textureLoad(t_history_state, tap, 0);
            if previous.x <= 0.0 || previous.y == 0.0 {
                continue;
            }
            if !is_virtual && abs(previous.x - expected) > expected * HISTORY_DEPTH_TOLERANCE {
                continue;
            }
            let aux = textureLoad(t_history_aux, tap, 0);
            let other = octahedral_decode(aux.xy);
            var valid = lobe_overlap(roughness, aux.w);
            if is_virtual {
                let then = history_world(tap, previous.x, size);
                let plane = abs(dot(normal, then - position)) / eye_distance;
                let apart = abs(aux.z - reach) / (aux.z + reach + 0.1 * eye_distance);
                valid *= reflection_normal_weight(normal, other, lobe)
                    * (1.0 - smoothstep(0.5 * VIRTUAL_ROUGHNESS, VIRTUAL_ROUGHNESS, abs(aux.w - roughness)))
                    * (1.0 - smoothstep(0.5 * VIRTUAL_PLANE, VIRTUAL_PLANE, plane))
                    * (1.0 - smoothstep(0.5 * VIRTUAL_REACH, VIRTUAL_REACH, apart));
            } else {
                let tolerance = clamp(roughness * roughness, 0.005, 0.06);
                valid *= smoothstep(1.0 - tolerance, 1.0 - 0.1 * tolerance, dot(normal, other));
            }
            if valid <= 1e-4 {
                continue;
            }
            let weight = bilinear * valid;
            let sample = textureLoad(t_history, tap, 0);
            inner[y * 2 + x] = sample;
            c_min = min(c_min, sample);
            c_max = max(c_max, sample);
            if valid > 0.5 {
                valid_count += 1u;
            }
            out.history += sample * weight;
            out.state += vec4<f32>(previous.x, abs(previous.y), previous.zw) * weight;
            out.lagged += select(0.0, weight, previous.y < 0.0);
            out.fast += load_history_fast(tap) * weight;
            out.aux += aux * weight;
            out.weight += weight;
        }
    }
    if out.weight > 1e-4 {
        let scale = 1.0 / out.weight;
        out.history *= scale;
        out.state *= scale;
        out.fast *= scale;
        out.aux *= scale;
        out.lagged *= scale;
        if cubic && valid_count == 4u {
            let f = blend;
            let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
            let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
            let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
            let w3 = f * f * (-0.5 + 0.5 * f);
            let w12 = w1 + w2;
            let total = w12.x * (w0.y + w12.y + w3.y) + (w0.x + w3.x) * w12.y;
            let ref_depth = out.state.x;
            let t0 = outer_history_tap(base + vec2<i32>(0, -1), inner[0], size, ref_depth, is_virtual);
            let t1 = outer_history_tap(base + vec2<i32>(1, -1), inner[1], size, ref_depth, is_virtual);
            let b0 = outer_history_tap(base + vec2<i32>(0, 2), inner[2], size, ref_depth, is_virtual);
            let b1 = outer_history_tap(base + vec2<i32>(1, 2), inner[3], size, ref_depth, is_virtual);
            let l0 = outer_history_tap(base + vec2<i32>(-1, 0), inner[0], size, ref_depth, is_virtual);
            let l1 = outer_history_tap(base + vec2<i32>(-1, 1), inner[2], size, ref_depth, is_virtual);
            let r0 = outer_history_tap(base + vec2<i32>(2, 0), inner[1], size, ref_depth, is_virtual);
            let r1 = outer_history_tap(base + vec2<i32>(2, 1), inner[3], size, ref_depth, is_virtual);
            let sharp = (
                (t0 * w1.x + t1 * w2.x) * w0.y
                + (l0 * w0.x + inner[0] * w1.x + inner[1] * w2.x + r0 * w3.x) * w1.y
                + (l1 * w0.x + inner[2] * w1.x + inner[3] * w2.x + r1 * w3.x) * w2.y
                + (b0 * w1.x + b1 * w2.x) * w3.y
            ) / total;
            out.history = mix(out.history, clamp(sharp, c_min, c_max), cubic_share);
        }
    }
    return out;
}

fn mixed(a: HistorySample, b: HistorySample, share: f32) -> HistorySample {
    return HistorySample(
        mix(a.history, b.history, share),
        mix(a.state, b.state, share),
        mix(a.fast, b.fast, share),
        mix(a.aux, b.aux, share),
        mix(a.lagged, b.lagged, share),
        1.0,
    );
}

fn store_nothing(pixel: vec2<i32>) {
    textureStore(resolved_state, pixel, vec4<f32>(0.0));
}

struct ReusedRay {
    value: vec4<f32>,
    reach: f32,
}

fn pack_rgb9e5(rgb: vec3<f32>) -> u32 {
    let c = clamp(rgb, vec3<f32>(0.0), vec3<f32>(65408.0));
    let peak = max(c.r, max(c.g, c.b));
    let exp_unbiased = max(i32(bitcast<u32>(peak) >> 23u) - 126, -15);
    let exp_biased = u32(clamp(exp_unbiased + 15, 0, 31));
    let scale = bitcast<f32>((151u - exp_biased) << 23u);
    let q = min(vec3<u32>(round(c * scale)), vec3<u32>(511u));
    return q.r | (q.g << 9u) | (q.b << 18u) | (exp_biased << 27u);
}

fn unpack_rgb9e5(p: u32) -> vec3<f32> {
    let exp_biased = p >> 27u;
    let inv_scale = bitcast<f32>((103u + exp_biased) << 23u);
    return vec3<f32>(f32(p & 511u), f32((p >> 9u) & 511u), f32((p >> 18u) & 511u)) * inv_scale;
}

fn store_reused(texel: vec2<i32>, value: vec4<f32>, reach: f32) {
    textureStore(
        reused_out,
        texel,
        vec4<u32>(pack_rgb9e5(value.rgb), pack2x16float(vec2<f32>(value.a, reach)), 0u, 0u),
    );
}

fn unpack_reused(packed: vec2<u32>) -> ReusedRay {
    let ar = unpack2x16float(packed.y);
    return ReusedRay(vec4<f32>(unpack_rgb9e5(packed.x), ar.x), ar.y);
}

fn reused_at(texel: vec2<i32>) -> ReusedRay {
    return unpack_reused(textureLoad(t_reused, texel, 0).xy);
}

@compute @workgroup_size(8, 8, 1)
fn reuse(@builtin(global_invocation_id) id: vec3<u32>) {
    let scale = trace_scale();
    let screen = vec2<i32>(textureDimensions(t_screen_depth));
    let limit = vec2<i32>(textureDimensions(t_traced)) - vec2<i32>(1);
    let texel = vec2<i32>(id.xy);
    if any(texel > limit) {
        return;
    }
    let centre = traced_texel(texel);
    let ray = traced_ray_at(texel);
    let resting = ray.reach == RESTING;
    if !resting && (centre.a < 0.0 || ray.reach < 0.0) {
        store_reused(texel, vec4<f32>(0.0), -1.0);
        return;
    }
    let pixel = min(traced_source(texel), screen - vec2<i32>(1));
    let roughness = ray.roughness;
    let normal = ray.normal;
    let offset = ray.offset;
    let eye_distance = max(length(offset), 1e-4);
    let exposure = view_exposure();
    let glossy = roughness > ROUGH.x;
    var reuse_share = smoothstep(0.1, 0.24, roughness);
    if reuse_share == 0.0 {
        let value = select(centre, glossy_ray(centre, exposure), glossy);
        store_reused(texel, value, ray.reach);
        return;
    }
    let vp = camera.view_proj;
    let focal = length(vec3<f32>(vp[0].y, vp[1].y, vp[2].y)) * f32(screen.y) * camera.viewport.w * 0.5;
    let contact = select(clamp(ray.reach / (eye_distance + ray.reach), 0.0, 1.0), 1.0, resting);
    let footprint_px = roughness * roughness * focal * contact;
    if !resting {
        reuse_share *= smoothstep(0.25, 1.5, footprint_px);
        if reuse_share <= 1e-4 {
            let value = select(centre, glossy_ray(centre, exposure), glossy);
            store_reused(texel, value, ray.reach);
            return;
        }
    }
    let rough = smoothstep(ROUGH.x, ROUGH.y, roughness);
    let radius = i32(round(roughness * 5.0));
    let base_stride = max((radius + scale - 1) / scale, 1);
    let sparse = ray_share() > 1 && roughness > RESTING_ROUGHNESS;
    let pitch = f32(scale * base_stride) * select(1.0, sqrt(f32(ray_share())), sparse);
    let spacings = clamp(footprint_px / (14.0 * pitch), 1.0, 4.0);
    let phase = screen_noise(vec2<f32>(id.xy), u32(params.march.w));
    let spacing = 1 + i32(floor(spacings * phase));
    let stride = base_stride * spacing;
    var width = max(f32(radius), f32(scale) * rough) * f32(spacing);
    if !resting {
        width = min(width, max(footprint_px, f32(scale)));
    }

    var middle = texel;
    var across = vec2<i32>(stride, 0);
    var down = vec2<i32>(0, stride);
    if sparse {
        let past = past_lattice(texel);
        middle -= select(past, -past, (u32(params.march.w) & 8u) != 0u);
        if ray_share() == 2 {
            across = vec2<i32>(stride, stride);
            down = vec2<i32>(stride, -stride);
            width *= 1.4142136;
        } else {
            across *= 2;
            down *= 2;
            width *= 1.5;
        }
    }
    let lobe = reflection_lobe_sharpness(roughness);
    let inv_width = 1.0 / width;
    let inv_plane = 1.0 / (REUSE_PLANE * eye_distance);
    let peak_scale = GLOSSY_PEAK / max(exposure, 1e-6);
    let inv_ln2 = 1.44269504;
    var current = vec4<f32>(0.0);
    var weights = 0.0;
    var nearness = 0.0;
    var nearness_weights = 0.0;
    let half_k = select(2, 1, width <= 1.0 && scale >= 2);
    for (var y = -half_k; y <= half_k; y += 1) {
        for (var x = -half_k; x <= half_k; x += 1) {
            if abs(x) + abs(y) > 2 {
                continue;
            }
            let other = middle + across * x + down * y;
            let source = traced_source(other);
            if any(other < vec2<i32>(0)) || any(other > limit) || any(source >= screen) {
                continue;
            }
            let apart = abs(vec2<f32>(source - pixel)) * inv_width;
            let tent = max(3.0 - apart, vec2<f32>(0.0));
            let linear_w = tent.x * tent.y;
            let tent_w = select(linear_w, linear_w * linear_w, sparse && ray_share() == 4);
            if tent_w <= 0.0 {
                continue;
            }
            let raw = textureLoad(t_traced, other, 0);
            if raw.a < 0.0 {
                continue;
            }
            let other_ray = traced_ray_at(other);
            let plane_term = abs(dot(normal, other_ray.offset - offset)) * inv_plane;
            if plane_term > 11.0 {
                continue;
            }
            let on_plane = exp2(-plane_term * inv_ln2);
            let near = tent_w * on_plane * lobe_overlap(roughness, other_ray.roughness)
                * select(reuse_share, 1.0, all(other == texel));
            let normal_term = lobe * max(1.0 - dot(normal, other_ray.normal), 0.0);
            if normal_term <= 11.0 {
                let traced = vec4<f32>(raw.rgb * raw.a, raw.a);
                let luma = dot(traced.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
                let value = vec4<f32>(traced.rgb * min(1.0, (peak_scale * max(traced.a, 0.0)) / max(luma, 1e-6)), traced.a);
                let weight = near * exp2(-normal_term * inv_ln2);
                current += value * weight;
                weights += weight;
            }
            nearness += near * eye_distance / (eye_distance + other_ray.reach);
            nearness_weights += near;
        }
    }
    if weights > 1e-8 {
        current /= weights;
    } else if resting {
        store_reused(texel, vec4<f32>(0.0), -1.0);
        return;
    } else {
        current = glossy_ray(centre, exposure);
    }
    nearness /= max(nearness_weights, 1e-6);
    let reach = min(eye_distance / max(nearness, 1e-6) - eye_distance, MISS_DISTANCE);
    store_reused(texel, current, reach);
}

struct NeighbourhoodBounds {
    low: f32,
    high: f32,
    others: f32,
    alike: f32,
}

fn gather_neighbourhood_bounds(
    pixel: vec2<i32>,
    scale: i32,
    limit: vec2<i32>,
    roughness: f32,
    normal: vec3<f32>,
    offset: vec3<f32>,
    eye_distance: f32,
    lobe: f32,
) -> NeighbourhoodBounds {
    var low = 1e9;
    var high = 0.0;
    var alike = 0.0;
    var sum_light = 0.0;
    let own = clamp(pixel / scale, vec2<i32>(0), limit);
    let sparse = ray_share() == 4 && roughness > RESTING_ROUGHNESS;
    let inv_upsample = 1.0 / (UPSAMPLE_DEPTH * eye_distance);
    if sparse {
        let shift = vec2<i32>(params.sampling.zw);
        let cell = (own - shift) - ((own - shift) & vec2<i32>(1)) + shift;
        for (var dy = 0; dy <= 1; dy += 1) {
            for (var dx = 0; dx <= 1; dx += 1) {
                let texel = cell + vec2<i32>(dx * 2, dy * 2);
                if any(texel < vec2<i32>(0)) || any(texel > limit) {
                    continue;
                }
                let reused = reused_at(texel);
                if reused.reach < 0.0 {
                    continue;
                }
                let ray = traced_ray_at(texel);
                let same = exp(-abs(dot(normal, ray.offset - offset)) * inv_upsample)
                    * reflection_normal_weight(normal, ray.normal, lobe)
                    * lobe_overlap(roughness, ray.roughness);
                if same > 0.5 {
                    let value = brightness(reused.value);
                    low = min(low, value);
                    high = max(high, value);
                    sum_light += value;
                    alike += 1.0;
                }
            }
        }
    } else {
        for (var dy = -1; dy <= 1; dy += 1) {
            for (var dx = -1; dx <= 1; dx += 1) {
                let texel = own + vec2<i32>(dx, dy);
                if any(texel < vec2<i32>(0)) || any(texel > limit) {
                    continue;
                }
                let reused = reused_at(texel);
                if reused.reach < 0.0 {
                    continue;
                }
                let ray = traced_ray_at(texel);
                let same = exp(-abs(dot(normal, ray.offset - offset)) * inv_upsample)
                    * reflection_normal_weight(normal, ray.normal, lobe)
                    * lobe_overlap(roughness, ray.roughness);
                if same > 0.5 {
                    let value = brightness(reused.value);
                    low = min(low, value);
                    high = max(high, value);
                    sum_light += value;
                    alike += 1.0;
                }
            }
        }
    }
    let others = (sum_light - high) / max(alike - 1.0, 1.0);
    return NeighbourhoodBounds(low, high, others, alike);
}

const RESOLVE_HALF_TILE: u32 = 6u;
var<workgroup> tile_has_glossy: atomic<u32>;
var<workgroup> tile_reused_val: array<vec4<f32>, 36>;
var<workgroup> tile_ray_norm_reach: array<vec4<f32>, 36>;
var<workgroup> tile_ray_offset: array<vec4<f32>, 36>;

@compute @workgroup_size(8, 8, 1)
fn resolve(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) local_index: u32,
    @builtin(global_invocation_id) id: vec3<u32>,
) {
    let size = vec2<u32>(textureDimensions(resolved));
    let in_bounds = all(id.xy < size);
    let pixel = vec2<i32>(id.xy);
    var depth = 0.0;
    var packed_surface = vec4<u32>(0u, 0u, 65535u, 0u);
    var roughness = 1.0;
    var is_glossy = false;
    if in_bounds {
        depth = screen_depth_texel(pixel);
        if depth > 0.0 && depth < 1.0 {
            packed_surface = textureLoad(t_surface, pixel, 0);
            roughness = f32(packed_surface.z >> 8u) / 255.0;
            is_glossy = roughness < params.shape.x;
        }
    }
    let scale = trace_scale();
    let limit = vec2<i32>(textureDimensions(t_reused)) - vec2<i32>(1);
    let tile_origin = (vec2<i32>(group.xy * 8u) - vec2<i32>(params.trace.yz) + vec2<i32>(scale)) / scale - vec2<i32>(1);
    if scale == 2 {
        if local_index == 0u {
            atomicStore(&tile_has_glossy, 0u);
        }
        workgroupBarrier();
        if is_glossy {
            atomicStore(&tile_has_glossy, 1u);
        }
        if workgroupUniformLoad(&tile_has_glossy) == 0u {
            if in_bounds {
                store_nothing(pixel);
            }
            return;
        }
        if local_index < RESOLVE_HALF_TILE * RESOLVE_HALF_TILE {
            let tx = i32(local_index % RESOLVE_HALF_TILE);
            let ty = i32(local_index / RESOLVE_HALF_TILE);
            let texel = tile_origin + vec2<i32>(tx, ty);
            if all(texel >= vec2<i32>(0)) && all(texel <= limit) {
                let reused = reused_at(texel);
                tile_reused_val[local_index] = reused.value;
                if reused.reach >= 0.0 {
                    let ray = traced_ray_at(texel);
                    tile_ray_norm_reach[local_index] = vec4<f32>(ray.normal, reused.reach);
                    tile_ray_offset[local_index] = vec4<f32>(ray.offset, ray.roughness);
                } else {
                    tile_ray_norm_reach[local_index] = vec4<f32>(0.0, 0.0, 0.0, -1.0);
                    tile_ray_offset[local_index] = vec4<f32>(0.0);
                }
            } else {
                tile_reused_val[local_index] = vec4<f32>(0.0);
                tile_ray_norm_reach[local_index] = vec4<f32>(0.0, 0.0, 0.0, -1.0);
                tile_ray_offset[local_index] = vec4<f32>(0.0);
            }
        }
        workgroupBarrier();
    }
    if !in_bounds {
        return;
    }
    if !is_glossy {
        store_nothing(pixel);
        return;
    }
    let normal = octahedral_decode(vec2<f32>(packed_surface.xy) / 65535.0);

    let rough = smoothstep(ROUGH.x, ROUGH.y, roughness);
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);
    let position = world_at(uv, depth);
    let eye = camera.camera_pos.xyz;
    let eye_distance = max(distance(eye, position), 1e-4);
    let view = (eye - position) / eye_distance;
    let offset = position - eye;
    let alpha = max(roughness * roughness, 1e-3);

    var current = vec4<f32>(0.0);
    var nearness = 0.0;
    var nearness_weights = 0.0;
    let screen = vec2<i32>(size);
    let lobe = reflection_lobe_sharpness(roughness);
    var weights = 0.0;
    var own_ray = false;
    if scale == 1 {
        let own = reused_at(clamp(pixel, vec2<i32>(0), limit));
        if own.reach >= 0.0 {
            current = own.value;
            weights = 1.0;
            own_ray = true;
            nearness = eye_distance / (eye_distance + own.reach);
            nearness_weights = 1.0;
        }
    } else {
        let base = (pixel - vec2<i32>(params.trace.yz) + vec2<i32>(scale)) / scale - vec2<i32>(1);
        let inv_scale = 1.0 / f32(scale);
        let inv_upsample = 1.0 / (UPSAMPLE_DEPTH * eye_distance);
        for (var y = 0; y < 2; y += 1) {
            for (var x = 0; x < 2; x += 1) {
                let texel = base + vec2<i32>(x, y);
                let source = traced_source(texel);
                if any(texel < vec2<i32>(0)) || any(texel > limit) || any(source >= screen) {
                    continue;
                }
                let apart = abs(vec2<f32>(source - pixel)) * inv_scale;
                let bilinear = max(1.0 - apart.x, 0.0) * max(1.0 - apart.y, 0.0);
                if bilinear <= 0.0 {
                    continue;
                }
                var reused_val: vec4<f32>;
                var reused_reach: f32;
                var ray_normal: vec3<f32>;
                var ray_offset: vec3<f32>;
                var ray_roughness: f32;
                if scale == 2 {
                    let lxy = texel - tile_origin;
                    let slot = u32(lxy.y * i32(RESOLVE_HALF_TILE) + lxy.x);
                    let nr = tile_ray_norm_reach[slot];
                    reused_reach = nr.w;
                    if reused_reach < 0.0 {
                        continue;
                    }
                    reused_val = tile_reused_val[slot];
                    ray_normal = nr.xyz;
                    ray_offset = tile_ray_offset[slot].xyz;
                    ray_roughness = tile_ray_offset[slot].w;
                } else {
                    let reused = reused_at(texel);
                    if reused.reach < 0.0 {
                        continue;
                    }
                    let ray = traced_ray_at(texel);
                    reused_val = reused.value;
                    reused_reach = reused.reach;
                    ray_normal = ray.normal;
                    ray_offset = ray.offset;
                    ray_roughness = ray.roughness;
                }
                let term = abs(dot(normal, ray_offset - offset)) * inv_upsample
                    + lobe * max(1.0 - dot(normal, ray_normal), 0.0);
                if term > 11.0 {
                    continue;
                }
                let weight = bilinear * exp(-term) * lobe_overlap(roughness, ray_roughness);
                if all(source == pixel) && weight > 1e-4 {
                    own_ray = true;
                }
                current += reused_val * weight;
                weights += weight;
                nearness += weight * eye_distance / (eye_distance + reused_reach);
                nearness_weights += weight;
            }
        }
    }
    let blank = weights <= 1e-4;
    if blank {
        current = vec4<f32>(0.0);
    } else {
        current /= weights;
    }
    nearness /= max(nearness_weights, 1e-6);
    let reach = min(eye_distance / max(nearness, 1e-6) - eye_distance, MISS_DISTANCE);
    let light = brightness(current);
    var bounds = NeighbourhoodBounds(1e9, 0.0, 0.0, 0.0);
    var bounds_ready = false;
    var frames = select(1.0, 0.0, blank);
    var result = current;
    var moments = vec2<f32>(light, light * light);
    var fast = current;
    var smoothed = reach;
    var lagging = 0.0;
    if params.history.x > 0.5 {
        let jitter_uv = params.jitter_shift.xy * vec2<f32>(0.5, -0.5) * camera.viewport.zw;
        let jitter = jitter_uv * vec2<f32>(size);
        let dejitter = jitter * (1.0 - smoothstep(0.21, 0.365, roughness));
        let clip = params.history_view_proj * vec4<f32>(position, 1.0);
        let motion = textureLoad(t_reflection_motion, pixel, 0);
        let object_uv = uv + jitter_uv - motion.rg;
        let camera_uv = select(object_uv, screen_uv(clip.xy / clip.w), clip.w > 0.0);
        let object_delta = (object_uv - camera_uv) * vec2<f32>(size);
        var object_moved = motion.b > 0.0
            && (dot(object_delta, object_delta) > 0.25
                || (clip.w > 0.0 && abs(motion.b - clip.w) > max(clip.w * 0.025, 0.02)));
        var surface_was = position;
        if object_moved {
            surface_was = history_world_at(object_uv, motion.b);
            let lift = abs(dot(normal, position - surface_was));
            if clip.w > 0.0 && lift < SLIDE_LIFT * eye_distance {
                let there = vec2<i32>(floor(camera_uv * vec2<f32>(size)));
                if all(there >= vec2<i32>(0)) && all(there < vec2<i32>(size)) {
                    let facing = octahedral_decode(textureLoad(t_history_aux, there, 0).xy);
                    if 1.0 - dot(normal, facing) < SLIDE_FACING {
                        object_moved = false;
                        surface_was = position;
                    }
                }
            }
        }
        var on_surface = HistorySample(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), 0.0, 0.0);
        var surface_at = vec2<f32>(id.xy);
        let expected_depth = select(clip.w, motion.b, object_moved);
        if expected_depth > 0.0 {
            let reproject_uv = select(camera_uv, object_uv, object_moved);
            surface_at = reproject_uv * vec2<f32>(size) - 0.5 - dejitter;
            on_surface = history_at(surface_at, size, expected_depth, position, normal, roughness, reach, eye_distance, false);
        }
        if on_surface.weight > 1e-3 {
            let was = eye_distance / (eye_distance + on_surface.aux.z);
            let near = select(mix(was, nearness, 1.0 / min(on_surface.state.y + 1.0, REACH_FRAMES)), was, blank);
            smoothed = min(eye_distance / max(near, 1e-6) - eye_distance, MISS_DISTANCE);
        }
        let eye_delta = eye - params.history_eye.xyz;
        let eye_moved = params.history_eye.w > 0.5 && dot(eye_delta, eye_delta) > 1e-8;
        var on_virtual = HistorySample(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), 0.0, 0.0);
        var virtual_at = surface_at;
        if eye_moved && !object_moved {
            let n_v = max(dot(normal, view), 1e-3);
            let curvature = surface_curvature(pixel, position, normal, size);
            let focus = 1.0 + 2.0 * curvature * smoothed * n_v;
            if focus > 0.1 {
                let apparent = smoothed / focus * dominant_factor(n_v, roughness);
                let behind = params.history_view_proj * vec4<f32>(position - view * apparent, 1.0);
                if behind.w > 0.0 {
                    virtual_at = screen_uv(behind.xy / behind.w) * vec2<f32>(size) - 0.5 - dejitter;
                    on_virtual = history_at(virtual_at, size, 0.0, position, normal, roughness, smoothed, eye_distance, true);
                    on_virtual.weight *= 1.0 - smoothstep(VIRTUAL_CURVE.x, VIRTUAL_CURVE.y, abs(curvature) * eye_distance);
                }
            }
        }
        let virtual_share = on_virtual.weight;
        let surface_share = (1.0 - virtual_share) * on_surface.weight;
        let total = virtual_share + surface_share;
        if total > 1e-3 && blank {
            let kept = mixed(on_surface, on_virtual, virtual_share / total);
            result = kept.history;
            fast = kept.fast;
            frames = kept.state.y;
            moments = kept.state.zw;
        } else if total > 1e-3 {
            let kept = mixed(on_surface, on_virtual, virtual_share / total);
            var history = kept.history;
            let still_most = mix(STILL_FRAMES.x, STILL_FRAMES.y, rough) * f32(scale);
            let moving_most = mix(MOVING_FRAMES.x, MOVING_FRAMES.y, rough);
            var surface_most = still_most;
            if eye_moved || object_moved {
                let turn = length(normalize(surface_was - params.history_eye.xyz) + view)
                    + distance(position, surface_was) / max(smoothed, 1e-3);
                surface_most = clamp(PARALLAX_SHARE * alpha / max(turn, 1e-6), moving_most, still_most);
            }
            let follow = min(still_most, max(16.0, 3.0 * surface_most));
            let virtual_most = mix(follow, still_most, smoothstep(ROUGH.y, 0.5, roughness));
            var most = (virtual_share * virtual_most + surface_share * surface_most) / total;
            let at = mix(surface_at, virtual_at, virtual_share / total);
            let drift = distance(at + dejitter - jitter, vec2<f32>(id.xy));
            let travel = max(length(at - round(at)), distance(virtual_at, surface_at));
            let diffusion = smoothstep(HISTORY_MOTION.x, HISTORY_MOTION.y, travel);
            let sharp_limit = mix(8.0, max(moving_most, f32(scale)), diffusion);
            most = mix(min(most, sharp_limit), most, smoothstep(0.17, 0.3, roughness));
            frames = min(kept.state.y * smoothstep(0.0, 0.5, total) + 1.0, most);

            let mean_light = kept.state.z;
            let spread = sqrt(max(kept.state.w - mean_light * mean_light, 0.0));
            let temporal_bound = mean_light * FIREFLY_RELATIVE
                + (FIREFLY_DEVIATIONS + FIREFLY_SHORT / max(kept.state.y, 1.0)) * spread
                + FIREFLY_FLOOR;
            let rays_light = brightness(current);
            let settled = smoothstep(FIREFLY_SETTLED.x, FIREFLY_SETTLED.y, kept.state.y)
                * (1.0 - smoothstep(FIREFLY_STILL.x, FIREFLY_STILL.y, drift));
            if rays_light > temporal_bound && roughness > ROUGH.x && settled < 1.0 {
                if !bounds_ready {
                    bounds = gather_neighbourhood_bounds(pixel, scale, limit, roughness, normal, offset, eye_distance, lobe);
                    bounds_ready = true;
                }
                let ceiling = select(temporal_bound, max(temporal_bound, bounds.others), bounds.alike >= 4.0);
                if rays_light > ceiling {
                    current *= mix(ceiling / rays_light, 1.0, settled);
                }
            }

            fast = mix(kept.fast, current, 1.0 / min(frames, FAST_FRAMES));
            let fast_spread = spread * sqrt(1.0 / (2.0 * min(frames, FAST_FRAMES) - 1.0));
            let parting = brightness(fast) - brightness(history);
            let gap = abs(parting)
                / (ANTILAG_DEVIATIONS * fast_spread + ANTILAG_FLOOR * mean_light + 1e-4);
            if gap > 1.0 {
                if !bounds_ready {
                    bounds = gather_neighbourhood_bounds(pixel, scale, limit, roughness, normal, offset, eye_distance, lobe);
                    bounds_ready = true;
                }
                var evidence = select(brightness(history), brightness(current), roughness <= ROUGH.x);
                if bounds.alike >= 4.0 {
                    evidence = select(bounds.high, bounds.low, parting > 0.0);
                }
                let confirmed = (evidence - brightness(history)) * sign(parting)
                    / max(abs(parting), 1e-6);
                lagging = smoothstep(1.0, 2.0, gap) * smoothstep(0.25, 0.5, confirmed);
            }
            let lag = lagging * kept.lagged;
            history = mix(history, fast, lag);
            frames = mix(frames, min(frames, FAST_FRAMES), lag);

            let parallax_share = smoothstep(0.01, 0.1, distance(virtual_at, surface_at));
            let fresh_share = 1.0 - smoothstep(1.0, 2.0, kept.state.y);
            let interp_share = max(
                max(mix(0.2, 1.0, smoothstep(0.08, 0.24, roughness)), fresh_share),
                select(parallax_share, 1.0, object_moved),
            );
            let sample_share = select(max(interp_share, lag), 1.0, own_ray);
            let blend_weight = sample_share / frames;
            result = mix(history, current, blend_weight);
            if !own_ray && sample_share < 1.0 {
                let counted = min(kept.state.y * smoothstep(0.0, 0.5, total) + sample_share, most);
                frames = mix(counted, min(counted, FAST_FRAMES), lag);
            }
            let kept_light = brightness(current);
            moments = mix(
                kept.state.zw,
                vec2<f32>(kept_light, kept_light * kept_light),
                (1.0 - lagging) * sample_share / min(frames, STATS_FRAMES),
            );
            let fast_light = brightness(fast);
            moments = mix(moments, vec2<f32>(fast_light, 1.25 * fast_light * fast_light), lag);
        }
    }
    if params.march.z > 0.5 && frames == 1.0 && roughness > RESTING_ROUGHNESS {
        if !bounds_ready {
            bounds = gather_neighbourhood_bounds(pixel, scale, limit, roughness, normal, offset, eye_distance, lobe);
            bounds_ready = true;
        }
        let ceiling = 0.25 / max(params.history.y, 1e-6) + 2.0 * bounds.others;
        if light > ceiling {
            result *= ceiling / light;
            fast = result;
            moments = vec2<f32>(ceiling, ceiling * ceiling);
        }
    }
    textureStore(resolved, pixel, result);
    let kept_depth = min(screen_linear_depth(depth), HISTORY_DEPTH_LIMIT);
    textureStore(resolved_state, pixel, vec4<f32>(kept_depth, select(frames, -frames, lagging > 0.5), moments));
    textureStore(aux_out, pixel, vec4<f32>(octahedral_encode(normal), smoothed, roughness));
    textureStore(fast_out, pixel, vec4<u32>(pack_fast(fast), 0u, 0u, 0u));
}
