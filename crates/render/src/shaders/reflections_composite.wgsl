@group(0) @binding(0) var t_reflection: texture_2d<f32>;
@group(0) @binding(1) var t_traced: texture_2d<f32>;
@group(0) @binding(2) var t_surface: texture_2d<u32>;
@group(0) @binding(3) var t_state: texture_2d<f32>;
@group(0) @binding(4) var t_aux: texture_2d<f32>;
struct CompositeParams {
    view: vec4<f32>,
    exposure: vec4<f32>,
    ray: vec4<f32>,
    ray_x: vec4<f32>,
    ray_y: vec4<f32>,
    projection: vec4<f32>,
}
@group(0) @binding(5) var<uniform> params: CompositeParams;
@group(0) @binding(6) var t_adapted_a: texture_2d<f32>;
@group(0) @binding(7) var t_adapted_b: texture_2d<f32>;
@group(0) @binding(8) var t_depth: texture_2d<f32>;
@group(0) @binding(9) var t_blue_noise: texture_2d<f32>;
@group(0) @binding(10) var filtered_out: texture_storage_2d<rgba16float, write>;

const SHORT_FRAMES: vec2<f32> = vec2<f32>(6.0, 24.0);
const SETTLED_RADIUS: vec2<f32> = vec2<f32>(2.5, 10.0);
const MOVING_RADIUS: f32 = 20.0;
const TAP_WEIGHT: vec2<f32> = vec2<f32>(0.55, 1.0);
const NORMAL_SHARPNESS: vec2<f32> = vec2<f32>(4.0, 1.0);
const PLANE_TOLERANCE: f32 = 0.012;
const FOOTPRINT_SPREAD: f32 = 1.0;
const EDGE_DEVIATIONS: f32 = 2.0;
const EDGE_FLOOR: f32 = 0.05;
const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);
const YOUNG_FRAMES: f32 = 6.0;
const TAU: f32 = 6.28318530718;

const SPIRAL: array<vec2<f32>, 12> = array<vec2<f32>, 12>(
    vec2<f32>(0.144338, 0.144338),
    vec2<f32>(-0.353277, -0.016026),
    vec2<f32>(0.275257, -0.380137),
    vec2<f32>(0.091345, 0.584359),
    vec2<f32>(-0.556706, -0.415033),
    vec2<f32>(0.706716, -0.023135),
    vec2<f32>(-0.437517, 0.591605),
    vec2<f32>(-0.107428, -0.783677),
    vec2<f32>(0.654008, 0.528619),
    vec2<f32>(-0.887602, 0.062216),
    vec2<f32>(0.545801, -0.759648),
    vec2<f32>(0.109537, 0.972765),
);
const SPIRAL_YOUNG: array<vec2<f32>, 12> = array<vec2<f32>, 12>(
    vec2<f32>(-0.204124, -0.204124),
    vec2<f32>(0.407857, 0.017863),
    vec2<f32>(-0.392490, 0.329157),
    vec2<f32>(0.080259, -0.607706),
    vec2<f32>(0.410687, 0.587200),
    vec2<f32>(-0.690254, -0.153516),
    vec2<f32>(0.659472, -0.380033),
    vec2<f32>(-0.246348, 0.778739),
    vec2<f32>(-0.365224, -0.785443),
    vec2<f32>(0.842975, 0.350368),
    vec2<f32>(-0.900150, 0.326188),
    vec2<f32>(0.458469, -0.877437),
);
const SPIRAL_CLEANUP: array<vec2<f32>, 8> = array<vec2<f32>, 8>(
    vec2<f32>(0.550000, 0.200000),
    vec2<f32>(-0.200000, 0.550000),
    vec2<f32>(-0.550000, -0.200000),
    vec2<f32>(0.200000, -0.550000),
    vec2<f32>(0.880000, -0.320000),
    vec2<f32>(0.320000, 0.880000),
    vec2<f32>(-0.880000, 0.320000),
    vec2<f32>(-0.320000, -0.880000),
);

fn linear_depth(pixel: vec2<i32>) -> f32 {
    let depth = textureLoad(t_depth, pixel, 0).r;
    return params.projection.y / max(depth + params.projection.x, 1e-7);
}

fn view_ray(pixel: vec2<i32>) -> vec3<f32> {
    let at = vec2<f32>(pixel);
    return params.ray.xyz + params.ray_x.xyz * at.x + params.ray_y.xyz * at.y;
}

fn depth_step(pixel: vec2<i32>, axis: vec2<i32>, centre: vec3<f32>, limit: vec2<i32>) -> vec3<f32> {
    let ahead = min(pixel + axis, limit);
    let behind = max(pixel - axis, vec2<i32>(0));
    let forward = view_ray(ahead) * linear_depth(ahead) - centre;
    let backward = centre - view_ray(behind) * linear_depth(behind);
    if all(ahead == pixel) {
        return backward;
    }
    if all(behind == pixel) || abs(dot(forward, centre)) <= abs(dot(backward, centre)) {
        return forward;
    }
    return backward;
}

fn depth_normal(pixel: vec2<i32>, centre: vec3<f32>, limit: vec2<i32>, shading: vec3<f32>) -> vec3<f32> {
    let across = depth_step(pixel, vec2<i32>(1, 0), centre, limit);
    let down = depth_step(pixel, vec2<i32>(0, 1), centre, limit);
    let n = cross(across, down);
    let length_squared = dot(n, n);
    return select(shading, n * inverseSqrt(length_squared), length_squared > 1e-30);
}

fn view_exposure() -> f32 {
    var exposure = params.exposure.x;
    if params.exposure.y > 0.5 {
        var adapted = textureLoad(t_adapted_a, vec2<i32>(0), 0).r;
        if params.exposure.z > 0.5 {
            adapted = textureLoad(t_adapted_b, vec2<i32>(0), 0).r;
        }
        exposure *= exp2(adapted);
    }
    return clamp(exposure, 1e-6, 1e6);
}

fn rotate_2d(v: vec2<f32>, cs: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(v.x * cs.x - v.y * cs.y, v.x * cs.y + v.y * cs.x);
}

struct Disk {
    pixel: vec2<i32>,
    limit: vec2<i32>,
    radius: f32,
    rot: vec2<f32>,
    normal: vec3<f32>,
    plane: vec4<f32>,
    sharpness: f32,
    roughness: f32,
    inv_plane_tol: f32,
    tap_weight: f32,
    light: f32,
    inv_edge: f32,
    edge: f32,
    compress: f32,
}

struct Tap {
    value: vec4<f32>,
    weight: f32,
}

const INV_LN2: f32 = 1.44269504;

fn filter_radius(
    roughness: f32,
    state: vec4<f32>,
    hit_reach: f32,
    luma: f32,
    short: f32,
) -> f32 {
    let lobe = smoothstep(0.12, 0.32, roughness);
    let spread = FOOTPRINT_SPREAD * roughness * roughness;
    let footprint = spread * hit_reach / (state.x + hit_reach) / max(params.view.x, 1e-6);
    let ray_share = max(params.view.w, 1.0);
    let effective_frames = max(abs(state.y) / ray_share, 1.0);
    let deviation = sqrt(max(state.w - state.z * state.z, 0.0));
    let rel_std_err = (deviation / sqrt(effective_frames)) / (max(state.z, luma) + 0.05);
    let variance_share = smoothstep(0.02, 0.16, rel_std_err);
    let settled_max = clamp(footprint * 0.125, SETTLED_RADIUS.x, SETTLED_RADIUS.y);
    let settled = mix(min(SETTLED_RADIUS.x, settled_max), settled_max, variance_share);
    return min(lobe * mix(settled, MOVING_RADIUS, short), footprint);
}

fn make_disk(
    pixel: vec2<i32>,
    limit: vec2<i32>,
    radius: f32,
    angle: f32,
    surface: vec4<u32>,
    roughness: f32,
    state: vec4<f32>,
    luma: f32,
    short: f32,
    young: f32,
    edge_strength: f32,
    allow_compress: bool,
) -> Disk {
    var disk: Disk;
    disk.pixel = pixel;
    disk.limit = limit;
    disk.radius = radius;
    disk.rot = vec2<f32>(cos(angle), sin(angle));
    disk.roughness = roughness;
    disk.light = luma;
    disk.compress = 0.0;
    if allow_compress && young > 0.0 {
        disk.compress = young * view_exposure();
    }
    disk.normal = octahedral_decode(vec2<f32>(surface.xy) / 65535.0);
    let alpha = max(roughness * roughness, 0.01);
    disk.sharpness = mix(NORMAL_SHARPNESS.x, NORMAL_SHARPNESS.y, short) / (alpha * alpha * mix(1.0, 16.0, young));
    disk.tap_weight = mix(TAP_WEIGHT.x, TAP_WEIGHT.y, short);
    let centre = view_ray(pixel) * linear_depth(pixel);
    let plane = depth_normal(pixel, centre, limit, disk.normal);
    disk.plane = vec4<f32>(
        dot(plane, params.ray.xyz),
        dot(plane, params.ray_x.xyz),
        dot(plane, params.ray_y.xyz),
        dot(plane, centre),
    );
    disk.inv_plane_tol = 1.0 / (PLANE_TOLERANCE * state.x);
    let deviation = sqrt(max(state.w - state.z * state.z, 0.0));
    disk.inv_edge = 1.0 / (EDGE_DEVIATIONS * deviation + EDGE_FLOOR * max(disk.light, state.z) + 1e-4);
    disk.edge = edge_strength * (1.0 - young);
    return disk;
}

fn disk_tap_group4(
    disk: Disk,
    s0: vec2<f32>,
    s1: vec2<f32>,
    s2: vec2<f32>,
    s3: vec2<f32>,
    radial_falloff: f32,
) -> Tap {
    let sp = array<vec2<f32>, 4>(s0, s1, s2, s3);
    var ats: array<vec2<i32>, 4>;
    var sts: array<vec2<f32>, 4>;
    for (var i = 0u; i < 4u; i += 1u) {
        let offset = rotate_2d(sp[i], disk.rot) * disk.radius;
        let at = clamp(disk.pixel + vec2<i32>(round(offset)), vec2<i32>(0), disk.limit);
        ats[i] = at;
        sts[i] = textureLoad(t_state, at, 0).xy;
    }
    var depth_terms: array<f32, 4>;
    var alive: array<bool, 4>;
    var surfs: array<vec3<u32>, 4>;
    for (var i = 0u; i < 4u; i += 1u) {
        let st = sts[i];
        var ok = st.x > 0.0 && st.y != 0.0;
        var dt = 12.0;
        if ok {
            let at = ats[i];
            let rise = disk.plane.x + disk.plane.y * f32(at.x) + disk.plane.z * f32(at.y);
            let off_plane = (rise * st.x - disk.plane.w) * disk.inv_plane_tol;
            dt = off_plane * off_plane;
            ok = dt <= 11.0;
        }
        depth_terms[i] = dt;
        alive[i] = ok;
        if ok {
            surfs[i] = textureLoad(t_surface, ats[i], 0).xyz;
        }
    }
    var weights: array<f32, 4>;
    var vals: array<vec4<f32>, 4>;
    for (var i = 0u; i < 4u; i += 1u) {
        var w = 0.0;
        if alive[i] {
            let other = octahedral_decode(vec2<f32>(surfs[i].xy) / 65535.0);
            let geom_term = disk.sharpness * max(1.0 - dot(disk.normal, other), 0.0) + depth_terms[i];
            if geom_term <= 11.0 {
                let radial_term = radial_falloff * dot(sp[i], sp[i]);
                w = disk.tap_weight * exp2(-(geom_term + radial_term) * INV_LN2)
                    * lobe_overlap(disk.roughness, f32(surfs[i].z >> 8u) / 255.0);
                vals[i] = textureLoad(t_traced, ats[i], 0);
            }
        }
        weights[i] = w;
    }
    var out = Tap(vec4<f32>(0.0), 0.0);
    let check_light = disk.edge > 1e-4 || disk.compress > 0.0;
    for (var i = 0u; i < 4u; i += 1u) {
        var w = weights[i];
        if w > 0.0 {
            let value = vals[i];
            if check_light {
                let value_light = dot(value.rgb, LUMA);
                if disk.edge > 1e-4 {
                    let apart = abs(value_light - disk.light) * disk.inv_edge;
                    w *= mix(1.0, exp2(-apart * INV_LN2), disk.edge);
                }
                out.value += value * (w / (1.0 + disk.compress * value_light));
            } else {
                out.value += value * w;
            }
            out.weight += w;
        }
    }
    return out;
}

@compute @workgroup_size(8, 8, 1)
fn spatial_filter(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = textureDimensions(filtered_out);
    if any(id.xy >= dims) {
        return;
    }
    let pixel = vec2<i32>(id.xy);
    let state = textureLoad(t_state, pixel, 0);
    if state.x <= 0.0 || state.y == 0.0 {
        return;
    }
    var traced = textureLoad(t_traced, pixel, 0);
    let surface = textureLoad(t_surface, pixel, 0);
    let roughness = f32(surface.z >> 8u) / 255.0;
    if roughness >= params.view.z - 0.04 {
        textureStore(filtered_out, pixel, traced);
        return;
    }
    let short = 1.0 - smoothstep(SHORT_FRAMES.x, SHORT_FRAMES.y, abs(state.y));
    let hit_reach = textureLoad(t_aux, pixel, 0).z;
    let luma = dot(traced.rgb, LUMA);
    let radius = filter_radius(roughness, state, hit_reach, luma, short);
    if radius < 1.0 {
        textureStore(filtered_out, pixel, traced);
        return;
    }
    let limit = vec2<i32>(dims) - vec2<i32>(1);
    let young = 1.0 - smoothstep(1.0, YOUNG_FRAMES, abs(state.y));
    let angle = textureLoad(t_blue_noise, pixel & vec2<i32>(63), 0).r * TAU;
    let edge_strength = mix(0.25, 1.0, short);
    let disk = make_disk(
        pixel,
        limit,
        radius,
        angle,
        surface,
        roughness,
        state,
        luma,
        short,
        young,
        edge_strength,
        true,
    );
    if disk.compress > 0.0 {
        traced /= 1.0 + disk.compress * luma;
    }
    var weight = 1.0;
    let g0 = disk_tap_group4(disk, SPIRAL[0], SPIRAL[1], SPIRAL[2], SPIRAL[3], 0.0);
    let g1 = disk_tap_group4(disk, SPIRAL[4], SPIRAL[5], SPIRAL[6], SPIRAL[7], 0.0);
    let g2 = disk_tap_group4(disk, SPIRAL[8], SPIRAL[9], SPIRAL[10], SPIRAL[11], 0.0);
    traced += g0.value + g1.value + g2.value;
    weight += g0.weight + g1.weight + g2.weight;
    if young > 0.0 {
        let y0 = disk_tap_group4(disk, SPIRAL_YOUNG[0], SPIRAL_YOUNG[1], SPIRAL_YOUNG[2], SPIRAL_YOUNG[3], 0.0);
        let y1 = disk_tap_group4(disk, SPIRAL_YOUNG[4], SPIRAL_YOUNG[5], SPIRAL_YOUNG[6], SPIRAL_YOUNG[7], 0.0);
        let y2 = disk_tap_group4(disk, SPIRAL_YOUNG[8], SPIRAL_YOUNG[9], SPIRAL_YOUNG[10], SPIRAL_YOUNG[11], 0.0);
        traced += y0.value + y1.value + y2.value;
        weight += y0.weight + y1.weight + y2.weight;
    }
    traced /= weight;
    if disk.compress > 0.0 {
        traced /= max(1.0 - disk.compress * dot(traced.rgb, LUMA), 1e-3);
    }
    textureStore(filtered_out, pixel, traced);
}

struct VertexOut {
    @builtin(position) position: vec4<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: VertexOut;
    out.position = vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
    return out;
}

fn unpack_rgb565(packed: u32) -> vec3<f32> {
    return vec3<f32>(
        f32((packed >> 11u) & 31u) / 31.0,
        f32((packed >> 5u) & 63u) / 63.0,
        f32(packed & 31u) / 31.0,
    );
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(in.position.xy);
    let environment = textureLoad(t_reflection, pixel, 0);
    if environment.a <= 0.0 {
        discard;
    }
    let surface = textureLoad(t_surface, pixel, 0);
    let roughness = f32(surface.z >> 8u) / 255.0;
    if roughness >= params.view.z {
        return vec4<f32>(environment.rgb, 0.0);
    }
    let albedo = unpack_rgb565(surface.w) * environment.a;
    let state = textureLoad(t_state, pixel, 0);
    if state.x <= 0.0 || state.y == 0.0 {
        return vec4<f32>(environment.rgb, 0.0);
    }
    var traced = textureLoad(t_traced, pixel, 0);
    if roughness < params.view.z - 0.04 {
        let short = 1.0 - smoothstep(SHORT_FRAMES.x, SHORT_FRAMES.y, abs(state.y));
        let hit_reach = textureLoad(t_aux, pixel, 0).z;
        let luma = dot(traced.rgb, LUMA);
        let wide_radius = filter_radius(roughness, state, hit_reach, luma, short);
        if wide_radius >= 1.0 {
            let young = 1.0 - smoothstep(1.0, YOUNG_FRAMES, abs(state.y));
            let cleanup_radius = min(
                wide_radius * mix(0.35, 0.45, young),
                mix(4.5, 8.0, short),
            );
            if cleanup_radius >= 1.0 {
                let limit = vec2<i32>(textureDimensions(t_traced)) - vec2<i32>(1);
                let angle = textureLoad(t_blue_noise, pixel & vec2<i32>(63), 0).g * TAU;
                let edge_strength = mix(0.35, 1.0, short);
                let disk = make_disk(
                    pixel,
                    limit,
                    cleanup_radius,
                    angle,
                    surface,
                    roughness,
                    state,
                    luma,
                    short,
                    young,
                    edge_strength,
                    false,
                );
                var weight = 1.0;
                let c0 = disk_tap_group4(disk, SPIRAL_CLEANUP[0], SPIRAL_CLEANUP[1], SPIRAL_CLEANUP[2], SPIRAL_CLEANUP[3], 0.5);
                traced += c0.value;
                weight += c0.weight;
                if short > 0.05 {
                    let c1 = disk_tap_group4(disk, SPIRAL_CLEANUP[4], SPIRAL_CLEANUP[5], SPIRAL_CLEANUP[6], SPIRAL_CLEANUP[7], 0.5);
                    traced += c1.value;
                    weight += c1.weight;
                }
                traced /= weight;
            }
        }
    }
    let traced_share = 1.0 - smoothstep(params.view.y, params.view.z, roughness);
    let confidence = saturate(traced.a) * traced_share;
    return vec4<f32>(environment.rgb * (1.0 - confidence) + traced.rgb * albedo * traced_share, 0.0);
}
