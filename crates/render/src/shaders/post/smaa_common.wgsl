// Adapted from the Ultra preset in SMAA.hlsl (Jimenez, Echevarria, Sousa and Gutierrez, 2012).

// Must stay byte-identical to `SmaaUniforms` in `render/post/smaa.rs`.
struct SmaaUniforms {
    sky_reprojection: mat4x4<f32>,
    metrics: vec4<f32>,
    render: vec4<f32>,
    subsample: vec4<f32>,
    state: vec4<f32>,
    exposure: vec4<f32>,
}

@group(0) @binding(0) var<uniform> smaa: SmaaUniforms;

const SMAA_THRESHOLD: f32 = 0.05;
const SMAA_MAX_SEARCH_STEPS: i32 = 32;
const SMAA_MAX_SEARCH_STEPS_DIAG: i32 = 16;
const SMAA_CORNER_ROUNDING: f32 = 25.0;
const SMAA_LOCAL_CONTRAST_ADAPTATION_FACTOR: f32 = 2.0;

const SMAA_AREATEX_MAX_DISTANCE: f32 = 16.0;
const SMAA_AREATEX_MAX_DISTANCE_DIAG: f32 = 20.0;
const SMAA_AREATEX_PIXEL_SIZE: vec2<f32> = vec2<f32>(1.0 / 160.0, 1.0 / 560.0);
const SMAA_AREATEX_SUBTEX_SIZE: f32 = 1.0 / 7.0;
const SMAA_SEARCHTEX_SIZE: vec2<f32> = vec2<f32>(66.0, 33.0);
const SMAA_SEARCHTEX_PACKED_SIZE: vec2<f32> = vec2<f32>(64.0, 16.0);
const SMAA_CORNER_ROUNDING_NORM: f32 = SMAA_CORNER_ROUNDING / 100.0;

const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);

struct FullscreenOut {
    @builtin(position) position: vec4<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> FullscreenOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    var out: FullscreenOut;
    out.position = vec4<f32>(positions[vertex_index], 0.0, 1.0);
    return out;
}

fn smaa_round(value: vec2<f32>) -> vec2<f32> {
    return sign(value) * floor(abs(value) + 0.5);
}

fn smaa_round4(value: vec4<f32>) -> vec4<f32> {
    return sign(value) * floor(abs(value) + 0.5);
}

fn smaa_bounds() -> array<vec2<i32>, 2> {
    let size = smaa.metrics.zw;
    let low = vec2<i32>(round(smaa.render.xy * size));
    let extent = max(vec2<i32>(round(smaa.render.zw * size)), vec2<i32>(1));
    return array<vec2<i32>, 2>(low, low + extent - 1);
}
