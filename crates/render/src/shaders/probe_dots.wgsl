struct Dots {
    view_proj: mat4x4<f32>,
    viewport: vec4<f32>,
    depth_map: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    eye: vec4<f32>,
    sky: vec4<f32>,
    steady: vec4<f32>,
}

@group(0) @binding(0) var<uniform> dots: Dots;
@group(0) @binding(1) var scene_depth: texture_depth_multisampled_2d;
@group(0) @binding(2) var probe_irradiance: texture_2d<f32>;
@group(0) @binding(3) var probe_data: texture_2d<f32>;
@group(0) @binding(4) var probe_cubes: texture_cube_array<f32>;
@group(0) @binding(5) var probe_sampler: sampler;
@group(0) @binding(6) var<storage, read> steady: array<vec4<f32>>;

struct Dot {
    @location(0) corner: vec4<f32>,
    @location(1) rotation: vec4<f32>,
    @location(2) params: vec4<u32>,
}

struct DotOut {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(linear) uv: vec2<f32>,
    @location(1) @interpolate(flat) centre: vec4<f32>,
    @location(2) @interpolate(flat) rotation: vec4<f32>,
    @location(3) @interpolate(flat) params: vec4<u32>,
    @location(4) @interpolate(flat) valid: f32,
}

const TILES_PER_ROW: u32 = 128u;

fn rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

@vertex
fn vs_dot(@builtin(vertex_index) index: u32, dot: Dot) -> DotOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let corner = corners[index];
    var centre = dot.corner.xyz;
    var valid = 1.0;
    if dot.params.y == 0u {
        let slot = dot.params.x;
        let data = textureLoad(
            probe_data,
            vec2<i32>(i32(slot % TILES_PER_ROW), i32(slot / TILES_PER_ROW)),
            0,
        );
        centre += rotate(dot.rotation, data.xyz);
        valid = data.w;
    }
    let radius = dot.corner.w;
    let reach = radius * 1.2;
    let world = centre + (dots.right.xyz * corner.x + dots.up.xyz * corner.y) * reach;
    var out: DotOut;
    out.position = dots.view_proj * vec4<f32>(world, 1.0);
    out.uv = corner * 1.2;
    out.centre = vec4<f32>(centre, radius);
    out.rotation = dot.rotation;
    out.params = dot.params;
    out.valid = valid;
    return out;
}

fn sign_not_zero(value: vec2<f32>) -> vec2<f32> {
    return select(vec2<f32>(-1.0), vec2<f32>(1.0), value >= vec2<f32>(0.0));
}

fn oct_encode(direction: vec3<f32>) -> vec2<f32> {
    let length_l1 = abs(direction.x) + abs(direction.y) + abs(direction.z);
    var point = direction.xy / max(length_l1, 1e-6);
    if direction.z < 0.0 {
        point = (vec2<f32>(1.0) - abs(point.yx)) * sign_not_zero(point);
    }
    return point;
}

fn probe_light(slot: u32, direction: vec3<f32>) -> vec4<f32> {
    let atlas = vec2<f32>(textureDimensions(probe_irradiance));
    let origin = vec2<f32>(f32(slot % TILES_PER_ROW), f32(slot / TILES_PER_ROW)) * 8.0;
    let uv = (origin + vec2<f32>(1.0) + (oct_encode(direction) * 0.5 + 0.5) * 6.0) / atlas;
    return textureSampleLevel(probe_irradiance, probe_sampler, uv, 0.0);
}

fn scene_farthest_around(pixel: vec2<i32>) -> f32 {
    let size = vec2<i32>(textureDimensions(scene_depth));
    var farthest = 1.0;
    for (var y = -1; y <= 1; y += 1) {
        for (var x = -1; x <= 1; x += 1) {
            let texel = clamp(pixel + vec2<i32>(x, y), vec2<i32>(0), size - 1);
            var depth = textureLoad(scene_depth, texel, 0);
            if dots.steady.x > 0.5 {
                let kept = steady[texel.y * size.x + texel.x];
                depth = min(depth, min(kept.x, kept.z));
            }
            farthest = min(farthest, depth);
        }
    }
    return farthest;
}

fn linear_to_srgb(value: vec3<f32>) -> vec3<f32> {
    let low = value * 12.92;
    let high = 1.055 * pow(max(value, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(high, low, value <= vec3<f32>(0.0031308));
}

@fragment
fn fs_dot(in: DotOut) -> @location(0) vec4<f32> {
    let r2 = dot(in.uv, in.uv);
    if r2 > 1.0 {
        discard;
    }
    let to_eye = normalize(dots.eye.xyz - in.centre.xyz);
    let n = normalize(dots.right.xyz * in.uv.x + dots.up.xyz * in.uv.y + to_eye * sqrt(1.0 - r2));
    let surface = in.centre.xyz + n * in.centre.w;
    let clip = dots.view_proj * vec4<f32>(surface, 1.0);
    let pixel = vec2<i32>(floor(in.position.xy * dots.depth_map.xy + dots.depth_map.zw));
    if scene_farthest_around(pixel) > (clip.z / clip.w) * 1.0005 {
        discard;
    }
    var colour: vec3<f32>;
    if in.params.y == 1u {
        let reflected = reflect(-to_eye, n);
        colour = textureSampleLevel(probe_cubes, probe_sampler, reflected, i32(in.params.z), 0.0).rgb;
    } else if in.valid < 0.5 {
        let stripe = step(0.5, fract((in.uv.x + in.uv.y) * 3.0));
        colour = mix(vec3<f32>(0.8, 0.05, 0.05), vec3<f32>(0.25, 0.0, 0.0), stripe);
        return vec4<f32>(linear_to_srgb(colour), 1.0);
    } else {
        let local = rotate(vec4<f32>(-in.rotation.xyz, in.rotation.w), n);
        let light = probe_light(in.params.x, local);
        colour = light.rgb + dots.sky.rgb * light.a;
    }
    colour = colour * dots.eye.w;
    colour = colour / (vec3<f32>(1.0) + colour);
    let rim = smoothstep(0.82, 1.0, r2);
    colour = mix(colour, colour * 0.35, rim);
    return vec4<f32>(linear_to_srgb(colour), 1.0);
}
