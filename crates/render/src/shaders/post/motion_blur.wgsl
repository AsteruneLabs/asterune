struct MotionBlurUniforms {
    sky_reprojection: mat4x4<f32>,
    viewport: vec4<f32>,
    params: vec4<f32>,
    world: vec4<f32>,
}

@group(0) @binding(0) var t_source: texture_2d<f32>;
@group(0) @binding(1) var t_motion: texture_2d<f32>;
@group(0) @binding(2) var t_depth: texture_depth_2d;
@group(0) @binding(3) var s_linear: sampler;
@group(0) @binding(4) var<uniform> blur: MotionBlurUniforms;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> Out {
    var positions = array<vec2<f32>, 3>(vec2(-1.0, -3.0), vec2(3.0, 1.0), vec2(-1.0, 1.0));
    var out: Out;
    out.position = vec4(positions[index], 0.0, 1.0);
    out.uv = out.position.xy * vec2(0.5, -0.5) + 0.5;
    return out;
}

fn gradient_noise(pixel: vec2<f32>, frame: f32) -> f32 {
    let p = pixel + 5.588238 * (frame % 64.0);
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

fn world_pixel(uv: vec2<f32>) -> vec2<i32> {
    return vec2<i32>((uv * blur.world.xy + blur.world.zw) * vec2<f32>(textureDimensions(t_depth)));
}

fn depth_at(pixel: vec2<i32>) -> f32 {
    let size = vec2<i32>(textureDimensions(t_depth));
    return textureLoad(t_depth, clamp(pixel, vec2<i32>(0), size - 1), 0);
}

fn motion_at(pixel: vec2<i32>, uv: vec2<f32>, depth: f32) -> vec2<f32> {
    var motion: vec2<f32>;
    if depth > 0.0 {
        let size = vec2<i32>(textureDimensions(t_motion));
        motion = textureLoad(t_motion, clamp(pixel, vec2<i32>(0), size - 1), 0).rg / blur.world.xy;
    } else {
        let local = (uv - blur.viewport.xy) / blur.viewport.zw;
        let ndc = vec2<f32>(local.x * 2.0 - 1.0, 1.0 - local.y * 2.0);
        let previous = blur.sky_reprojection * vec4<f32>(ndc, 0.0, 1.0);
        if previous.w <= 0.0 {
            return vec2<f32>(0.0);
        }
        let previous_ndc = previous.xy / previous.w;
        let previous_local = vec2<f32>(previous_ndc.x * 0.5 + 0.5, 0.5 - previous_ndc.y * 0.5);
        motion = uv - (blur.viewport.xy + previous_local * blur.viewport.zw);
    }
    motion *= blur.params.x;
    let length_uv = length(motion);
    if length_uv > blur.params.w {
        motion *= blur.params.w / length_uv;
    }
    return motion;
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(t_source));
    let pixel = world_pixel(in.uv);
    let centre = textureSampleLevel(t_source, s_linear, in.uv, 0.0);
    let depth = depth_at(pixel);
    let motion = motion_at(pixel, in.uv, depth);
    let reach = length(motion * size);
    if reach < 0.5 {
        return centre;
    }
    let taps = max(i32(blur.params.y), 1);
    let noise = gradient_noise(in.position.xy, blur.params.z);
    var sum = centre.rgb;
    var weight = 1.0;
    for (var index = 0; index < taps; index++) {
        let offset = (f32(index) + noise) / f32(taps) - 0.5;
        let uv = in.uv + motion * offset;
        let tap_pixel = world_pixel(uv);
        let tap_depth = depth_at(tap_pixel);
        var tap_weight = 1.0;
        if tap_depth > depth {
            let distance = abs(offset) * reach;
            let tap_reach = 0.5 * length(motion_at(tap_pixel, uv, tap_depth) * size);
            tap_weight = clamp(tap_reach - distance + 1.0, 0.0, 1.0);
        }
        sum += textureSampleLevel(t_source, s_linear, uv, 0.0).rgb * tap_weight;
        weight += tap_weight;
    }
    return vec4<f32>(sum / weight, centre.a);
}
