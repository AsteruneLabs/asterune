@group(0) @binding(1) var t_current: texture_2d<f32>;
@group(0) @binding(2) var t_previous: texture_2d<f32>;
@group(0) @binding(3) var t_depth: texture_depth_2d;
@group(0) @binding(4) var t_motion: texture_2d<f32>;
@group(0) @binding(5) var s_linear: sampler;
@group(0) @binding(6) var o_color: texture_storage_2d<rgba16float, write>;
@group(0) @binding(7) var t_previous_speed: texture_2d<f32>;
@group(0) @binding(8) var o_speed: texture_storage_2d<r32float, write>;
@group(0) @binding(9) var t_adapted_a: texture_2d<f32>;
@group(0) @binding(10) var t_adapted_b: texture_2d<f32>;

const REPROJECTION_WEIGHT_SCALE: f32 = 30.0;
const FULL_CLAMP_SPEED: f32 = 0.25;

fn sky_motion(uv: vec2<f32>) -> vec2<f32> {
    let local = (uv - smaa.render.xy) / smaa.render.zw;
    let ndc = vec2<f32>(local.x * 2.0 - 1.0, 1.0 - local.y * 2.0);
    let previous = smaa.sky_reprojection * vec4<f32>(ndc, 0.0, 1.0);
    if previous.w <= 0.0 {
        return vec2<f32>(0.0);
    }
    let previous_ndc = previous.xy / previous.w;
    let previous_local = vec2<f32>(previous_ndc.x * 0.5 + 0.5, 0.5 - previous_ndc.y * 0.5);
    return (local - previous_local) * smaa.render.zw;
}

fn compress(rgb: vec3<f32>, exposure: f32) -> vec3<f32> {
    let exposed = max(rgb, vec3<f32>(0.0)) * exposure;
    return exposed / (1.0 + dot(exposed, LUMA));
}

fn expand(compressed: vec3<f32>, exposure: f32) -> vec3<f32> {
    return compressed / max(1.0 - dot(compressed, LUMA), 1e-4) / exposure;
}

fn previous_at(uv: vec2<f32>, low: vec2<f32>, high: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(t_previous, s_linear, clamp(uv, low, high), 0.0).rgb;
}

fn previous_catmull_rom(uv: vec2<f32>, low: vec2<f32>, high: vec2<f32>) -> vec3<f32> {
    let size = smaa.metrics.zw;
    let texel = smaa.metrics.xy;
    let position = uv * size;
    let centre = floor(position - 0.5) + 0.5;
    let f = position - centre;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let middle = (centre + w2 / w12) * texel;
    let first = (centre - 1.0) * texel;
    let last = (centre + 2.0) * texel;
    let weights = vec4<f32>(w12.x * w0.y, w0.x * w12.y, w12.x * w12.y, w3.x * w12.y);
    let bottom = w12.x * w3.y;
    let sum = (previous_at(vec2<f32>(middle.x, first.y), low, high) * weights.x
        + previous_at(vec2<f32>(first.x, middle.y), low, high) * weights.y
        + previous_at(middle, low, high) * weights.z
        + previous_at(vec2<f32>(last.x, middle.y), low, high) * weights.w
        + previous_at(vec2<f32>(middle.x, last.y), low, high) * bottom);
    return max(sum / (dot(weights, vec4<f32>(1.0)) + bottom), vec3<f32>(0.0));
}

@compute @workgroup_size(8, 8, 1)
fn cs_resolve(@builtin(global_invocation_id) id: vec3<u32>) {
    let bounds = smaa_bounds();
    let pixel = vec2<i32>(id.xy);
    let size = smaa.metrics.zw;
    if any(vec2<f32>(pixel) >= size) {
        return;
    }
    if any(pixel < bounds[0]) || any(pixel > bounds[1]) {
        textureStore(o_color, pixel, textureLoad(t_current, pixel, 0));
        textureStore(o_speed, pixel, vec4<f32>(0.0));
        return;
    }
    let uv = (vec2<f32>(pixel) + 0.5) * smaa.metrics.xy;

    var nearest = pixel;
    var nearest_depth = textureLoad(t_depth, pixel, 0);
    for (var side = 0; side < 9; side += 1) {
        let at = clamp(pixel + vec2<i32>(side % 3 - 1, side / 3 - 1), bounds[0], bounds[1]);
        let depth = textureLoad(t_depth, at, 0);
        if depth > nearest_depth {
            nearest_depth = depth;
            nearest = at;
        }
    }
    var motion = textureLoad(t_motion, nearest, 0).rg;
    if nearest_depth <= 0.0 && smaa.state.y < 0.5 {
        motion = sky_motion(uv);
    }
    let speed = length(motion);
    textureStore(o_speed, pixel, vec4<f32>(speed, 0.0, 0.0, 0.0));

    let current_rgb = textureLoad(t_current, pixel, 0).rgb;
    let low = smaa.render.xy + 0.5 * smaa.metrics.xy;
    let high = smaa.render.xy + smaa.render.zw - 0.5 * smaa.metrics.xy;
    let previous_uv = uv - motion;
    if smaa.state.x > 0.5 || any(previous_uv < smaa.render.xy)
        || any(previous_uv > smaa.render.xy + smaa.render.zw) {
        textureStore(o_color, pixel, vec4<f32>(current_rgb, 1.0));
        return;
    }

    let previous_pixel = clamp(vec2<i32>(floor(previous_uv * size)), bounds[0], bounds[1]);
    let previous_speed = textureLoad(t_previous_speed, previous_pixel, 0).r;
    let weight = 0.5 * saturate(1.0 - sqrt(abs(speed - previous_speed)) * REPROJECTION_WEIGHT_SCALE);

    let exposure = smaa_exposure();
    let current = compress(current_rgb, exposure);
    var previous = compress(previous_catmull_rom(previous_uv, low, high), exposure);

    var lowest = current;
    var highest = current;
    for (var side = 0; side < 9; side += 1) {
        if side == 4 {
            continue;
        }
        let at = clamp(pixel + vec2<i32>(side % 3 - 1, side / 3 - 1), bounds[0], bounds[1]);
        let neighbour = compress(textureLoad(t_current, at, 0).rgb, exposure);
        lowest = min(lowest, neighbour);
        highest = max(highest, neighbour);
    }
    let clamping = saturate(length(motion * size) / FULL_CLAMP_SPEED);
    previous = mix(previous, clamp(previous, lowest, highest), clamping);

    let resolved = expand(mix(current, previous, weight), exposure);
    textureStore(o_color, pixel, vec4<f32>(resolved, 1.0));
}
