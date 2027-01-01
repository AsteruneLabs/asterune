@group(0) @binding(3) var t_environment: texture_cube<f32>;
@group(0) @binding(4) var s_environment: sampler;

struct ScreenProbeParams {
    ndc_to_world: mat4x4<f32>,
    history_view_proj: mat4x4<f32>,
    shape: vec4<f32>,
}

@group(1) @binding(0) var<uniform> probe_params: ScreenProbeParams;
@group(1) @binding(1) var t_surface: texture_2d<u32>;
@group(1) @binding(2) var t_history_light: texture_2d<f32>;
@group(1) @binding(3) var t_history_geo: texture_2d<f32>;
@group(1) @binding(4) var out_light: texture_storage_2d<rgba16float, write>;
@group(1) @binding(5) var out_geo: texture_storage_2d<rgba32float, write>;

// Must match `SCREEN_PROBE_TILE` in `render/post/screen_probes.rs`.
const SCREEN_PROBE_TILE: u32 = 16u;

fn probe_octahedral_decode(encoded: vec2<f32>) -> vec3<f32> {
    let f = encoded * 2.0 - 1.0;
    var n = vec3<f32>(f.x, f.y, 1.0 - abs(f.x) - abs(f.y));
    let t = max(-n.z, 0.0);
    n.x += select(t, -t, n.x >= 0.0);
    n.y += select(t, -t, n.y >= 0.0);
    return normalize(n);
}

fn probe_octahedral_encode(n: vec3<f32>) -> vec2<f32> {
    let l1 = abs(n.x) + abs(n.y) + abs(n.z);
    var p = n.xy / l1;
    if n.z < 0.0 {
        p = (vec2<f32>(1.0) - abs(p.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));
    }
    return p;
}

fn probe_normal_code(n: vec3<f32>) -> f32 {
    let q = vec2<u32>(round((probe_octahedral_encode(n) * 0.5 + 0.5) * 1023.0));
    return f32(1u + q.x * 1024u + q.y);
}

fn probe_normal_from_code(code: f32) -> vec3<f32> {
    let v = u32(code) - 1u;
    return probe_octahedral_decode(vec2<f32>(f32(v / 1024u), f32(v % 1024u)) / 1023.0);
}

fn probe_world_at(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let world = probe_params.ndc_to_world * vec4<f32>(screen_ndc(uv), depth, 1.0);
    return world.xyz / world.w;
}

fn probe_sky(direction: vec3<f32>) -> vec3<f32> {
    return textureSampleLevel(t_environment, s_environment, direction, gi.params.z).rgb * gi.params.y;
}

const PROBE_RAYS_MAX: u32 = 64u;
var<workgroup> ray_light: array<vec4<f32>, 64>;

@compute @workgroup_size(64, 1, 1)
fn trace_probes(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) ray: u32,
) {
    let probes = vec2<u32>(textureDimensions(out_light));
    if any(group.xy >= probes) {
        return;
    }
    let tile = vec2<i32>(group.xy);
    let size = vec2<u32>(textureDimensions(t_screen_depth));
    let frame = u32(probe_params.shape.x);
    let jitter = screen_noise_2d(group.xy, frame);
    let pixel = min(
        vec2<u32>(group.xy * SCREEN_PROBE_TILE) + vec2<u32>(jitter * f32(SCREEN_PROBE_TILE)),
        size - vec2<u32>(1u),
    );
    let depth = screen_depth_texel(vec2<i32>(pixel));
    let uv = (vec2<f32>(pixel) + 0.5) / vec2<f32>(size);
    let position = probe_world_at(uv, depth);
    let packed = textureLoad(t_surface, vec2<i32>(pixel), 0);
    let normal = probe_octahedral_decode(vec2<f32>(packed.xy) / 65535.0);
    let first = gi_cascade_at(0u, position);
    if depth <= 0.0 || !gi_on() || first >= gi_cascade_count() {
        if ray == 0u {
            textureStore(out_light, tile, vec4<f32>(0.0));
            textureStore(out_geo, tile, vec4<f32>(0.0));
        }
        return;
    }

    let rays = clamp(u32(probe_params.shape.y), 1u, PROBE_RAYS_MAX);
    var sample = vec4<f32>(0.0, 0.0, 0.0, -1.0);
    if ray < rays {
        let helper = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(normal.y) > 0.9);
        let tangent = normalize(cross(helper, normal));
        let bitangent = cross(normal, tangent);
        let turn = screen_noise_2d(group.xy + vec2<u32>(17u, 5u), frame);
        let voxel = gi_voxel_size(first);
        let u = fract((f32(ray) + turn.x) / f32(rays));
        let phi = 6.2831853 * fract(f32(ray) * 0.618034 + turn.y);
        let r = sqrt(u);
        let local = vec3<f32>(r * cos(phi), r * sin(phi), sqrt(max(1.0 - u, 0.0)));
        let direction = normalize(tangent * local.x + bitangent * local.y + normal * local.z);
        let start = position + normal * (1.5 * voxel) + direction * (0.5 * voxel);
        let hit = gi_march(start, direction, first, 30.0);
        if hit.hit {
            if distance(hit.position, start) >= 0.5 * voxel {
                let surface = gi_hit_light(hit.cascade, hit.position, direction);
                let lit = select(vec3<f32>(0.0), min(surface.rgb, vec3<f32>(1024.0)), surface.a <= 0.5);
                sample = vec4<f32>(lit, 0.0);
            }
        } else {
            sample = vec4<f32>(probe_sky(direction), 1.0);
        }
    }
    ray_light[ray] = sample;
    workgroupBarrier();
    if ray != 0u {
        return;
    }
    let weights = vec3<f32>(0.2126, 0.7152, 0.0722);
    var mean = 0.0;
    var valid = 0.0;
    for (var i = 0u; i < rays; i += 1u) {
        let value = ray_light[i];
        if value.w >= 0.0 {
            mean += dot(value.rgb, weights);
            valid += 1.0;
        }
    }
    let ceiling = 8.0 * mean / max(valid, 1.0) + 1e-3;
    var light = vec3<f32>(0.0);
    var sky = 0.0;
    var counted = 0.0;
    for (var i = 0u; i < rays; i += 1u) {
        let value = ray_light[i];
        if value.w >= 0.0 {
            let level = dot(value.rgb, weights);
            light += value.rgb * min(1.0, ceiling / max(level, 1e-6));
            sky += value.w;
            counted += 1.0;
        }
    }
    if counted < 0.5 {
        textureStore(out_light, tile, vec4<f32>(0.0));
        textureStore(out_geo, tile, vec4<f32>(0.0));
        return;
    }
    var result = vec4<f32>(light / counted, sky / counted);
    if probe_params.shape.z > 0.5 {
        let clip = probe_params.history_view_proj * vec4<f32>(position, 1.0);
        if clip.w > 0.0 {
            let ndc = clip.xy / clip.w;
            let previous_uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
            if all(previous_uv > vec2<f32>(0.0)) && all(previous_uv < vec2<f32>(1.0)) {
                let probe_pos = vec2<f32>(tile) + (previous_uv - uv) * vec2<f32>(size) / f32(SCREEN_PROBE_TILE);
                let base_tile = vec2<i32>(floor(probe_pos));
                let blend = fract(probe_pos);
                let distance_to_eye = distance(position, camera.camera_pos.xyz);
                var hist_sum = vec4<f32>(0.0);
                var hist_w = 0.0;
                for (var dy = 0; dy < 2; dy += 1) {
                    for (var dx = 0; dx < 2; dx += 1) {
                        let tap = base_tile + vec2<i32>(dx, dy);
                        if any(tap < vec2<i32>(0)) || any(tap >= vec2<i32>(probes)) {
                            continue;
                        }
                        let geo = textureLoad(t_history_geo, tap, 0);
                        if geo.w < 1.0 {
                            continue;
                        }
                        let previous_normal = probe_normal_from_code(geo.w);
                        let facing = smoothstep(0.85, 0.98, dot(previous_normal, normal));
                        let plane = abs(dot(position - geo.xyz, normal));
                        let plane_w = 1.0 - smoothstep(0.02 * distance_to_eye + 0.04, 0.06 * distance_to_eye + 0.12, plane);
                        let dist_w = 1.0 - smoothstep(0.06 * distance_to_eye + 0.25, 0.14 * distance_to_eye + 0.7, distance(position, geo.xyz));
                        let bilinear = select(1.0 - blend.x, blend.x, dx == 1)
                            * select(1.0 - blend.y, blend.y, dy == 1);
                        let w = bilinear * facing * plane_w * dist_w;
                        if w > 1e-4 {
                            hist_sum += textureLoad(t_history_light, tap, 0) * w;
                            hist_w += w;
                        }
                    }
                }
                if hist_w > 1e-3 {
                    let history = hist_sum / hist_w;
                    result = mix(result, history, probe_params.shape.w * smoothstep(0.0, 0.35, hist_w));
                }
            }
        }
    }
    textureStore(out_light, tile, result);
    textureStore(out_geo, tile, vec4<f32>(position, probe_normal_code(normal)));
}

@group(1) @binding(6) var t_traced_light: texture_2d<f32>;
@group(1) @binding(7) var t_traced_geo: texture_2d<f32>;
@group(1) @binding(8) var filtered: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8, 1)
fn filter_probes(@builtin(global_invocation_id) id: vec3<u32>) {
    let probes = vec2<i32>(textureDimensions(t_traced_light));
    let tile = vec2<i32>(id.xy);
    if any(tile >= probes) {
        return;
    }
    let geo = textureLoad(t_traced_geo, tile, 0);
    if geo.w < 1.0 {
        textureStore(filtered, tile, vec4<f32>(0.0));
        return;
    }
    let normal = probe_normal_from_code(geo.w);
    let reach = 0.02 * distance(geo.xyz, camera.camera_pos.xyz) + 0.05;
    let centre = textureLoad(t_traced_light, tile, 0);
    let centre_level = log2(dot(centre.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)) + 1e-4);
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    for (var y = -3; y <= 3; y += 1) {
        for (var x = -3; x <= 3; x += 1) {
            let other_tile = tile + vec2<i32>(x, y);
            if any(other_tile < vec2<i32>(0)) || any(other_tile >= probes) {
                continue;
            }
            let other = textureLoad(t_traced_geo, other_tile, 0);
            if other.w < 1.0 {
                continue;
            }
            let other_normal = probe_normal_from_code(other.w);
            let facing = pow(max(dot(other_normal, normal), 0.0), 8.0);
            let apart = other.xyz - geo.xyz;
            let plane = max(abs(dot(apart, normal)), abs(dot(apart, other_normal)));
            let near = 1.0 - smoothstep(reach * 6.0, reach * 12.0, length(apart));
            let spread = exp(-f32(x * x + y * y) / 8.0);
            let w = facing * (1.0 - smoothstep(0.0, reach * 2.0, plane)) * near * spread;
            let other_light = textureLoad(t_traced_light, other_tile, 0);
            let level = log2(dot(other_light.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)) + 1e-4);
            let alike = exp(-max(abs(level - centre_level) - 1.0, 0.0) * 1.5);
            sum += other_light * w * alike;
            total += w * alike;
        }
    }
    textureStore(filtered, tile, sum / max(total, 1e-4));
}
