// Must stay byte-identical to `TemporalUniforms` in `render/post/temporal.rs`.
struct TemporalUniforms {
    reprojection: mat4x4<f32>,
    display: vec4<f32>,
    render: vec4<f32>,
    jitter: vec4<f32>,
    state: vec4<f32>,
    exposure: vec4<f32>,
    cycle: vec4<f32>,
    epoch: vec4<u32>,
}

@group(0) @binding(0) var<uniform> taa: TemporalUniforms;

const DILATE_TILE: u32 = 16u;
const DILATE_APRON: u32 = 18u;
const TILE_X: u32 = 16u;
const TILE_Y: u32 = 8u;
const APRON_X: u32 = 18u;
const APRON_Y: u32 = 10u;

const SKY_DISTANCE: f32 = 65504.0;

fn render_bounds(size: vec2<f32>) -> array<vec2<i32>, 2> {
    let low = vec2<i32>(round(taa.render.xy * size));
    let extent = max(vec2<i32>(round(taa.render.zw * size)), vec2<i32>(1));
    return array<vec2<i32>, 2>(low, low + extent - 1);
}

fn camera_motion(uv: vec2<f32>, depth: f32) -> vec2<f32> {
    let local = (uv - taa.render.xy) / taa.render.zw;
    let ndc = vec2<f32>(local.x * 2.0 - 1.0, 1.0 - local.y * 2.0);
    let previous = taa.reprojection * vec4<f32>(ndc, depth, 1.0);
    if previous.w <= 0.0 {
        return vec2<f32>(0.0);
    }
    let previous_ndc = previous.xy / previous.w;
    let previous_local = vec2<f32>(previous_ndc.x * 0.5 + 0.5, 0.5 - previous_ndc.y * 0.5);
    return (local - previous_local) * taa.render.zw;
}

fn encode_distance(distance: f32) -> u32 {
    return (taa.epoch.x << 26u) | ((0x7fffffffu - bitcast<u32>(max(distance, 1e-6))) >> 5u);
}

fn decode_distance(stored: u32) -> f32 {
    if (stored >> 26u) != taa.epoch.x {
        return 0.0;
    }
    return bitcast<f32>(0x7fffffffu - ((stored & 0x3ffffffu) << 5u));
}

fn pack_spread(far: f32, near: f32, moving: bool) -> u32 {
    return pack2x16float(vec2<f32>(select(far, -far, moving), near));
}

fn spread_far(spread: u32) -> f32 {
    return abs(unpack2x16float(spread).x);
}

fn spread_near(spread: u32) -> f32 {
    return unpack2x16float(spread).y;
}

fn spread_moving(spread: u32) -> bool {
    return (spread & 0x8000u) != 0u;
}
