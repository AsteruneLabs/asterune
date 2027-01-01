// Must stay byte-identical to `CameraUniforms` in `render/uniforms.rs`.

struct CameraUniforms {
    view_proj:         mat4x4<f32>,
    cascade_view_proj: array<mat4x4<f32>, 6>,
    cascade_blend:     array<vec4<f32>, 6>,
    camera_pos:        vec4<f32>,
    sun_dir:           vec4<f32>,
    ambient:           vec4<f32>,
    indoor_ambient:    vec4<f32>,
    fog_color:         vec4<f32>,
    fog_params:        vec4<f32>,
    local_shadow_matrices: array<mat4x4<f32>, 16>,
    local_meta:        vec4<f32>,
    key_color:         vec4<f32>,
    fill_color:        vec4<f32>,
    lighting_params:   vec4<f32>,
    light_grid_origin: vec4<f32>,
    light_grid_size:   vec4<f32>,
    light_grid_border: vec4<f32>,
    submerged_water: vec4<f32>,
    atmosphere_color:  vec4<f32>,
    atmosphere_decay:  vec4<f32>,
    atmosphere_params: vec4<f32>,
    auto_exposure:     vec4<f32>,
    projection:        vec4<f32>,
    viewport:          vec4<f32>,
    screen_space:      vec4<f32>,
    distance:          vec4<f32>,
    weather:           vec4<f32>,
    // X stores snow coverage. Y disables dynamic GI during probe bakes to avoid double counting.
    effects:           vec4<f32>,
    clip_plane:        vec4<f32>,
}


@group(0) @binding(0) var<uniform> camera: CameraUniforms;

// Layout must match `TemporalView` in `render/post/temporal.rs`.
struct TemporalView {
    unjittered_view_proj: mat4x4<f32>,
    previous_view_proj:   mat4x4<f32>,
    motion_scale:         vec2<f32>,
    texture_gradient_scale: f32,
    parallax_steps:       f32,
    pixel:                vec4<f32>,
}

@group(0) @binding(26) var<uniform> temporal: TemporalView;

fn texture_gradient(gradient: vec2<f32>) -> vec2<f32> {
    let scale = temporal.texture_gradient_scale;
    return gradient * select(1.0, scale, scale > 0.0);
}

// Variant bits must match `Off` in `render/world_variants.rs` and the flags used by `screen_has`.
const WORLD_OFF: u32 = 0u;
const WORLD_SCREEN_OFF: u32 = 0u;

const OFF_LOCAL_LIGHTS: u32 = 1u;
const OFF_AREA_LIGHTS: u32 = 2u;
const OFF_LIGHT_SHADOWS: u32 = 4u;
const OFF_LIGHT_TEXTURES: u32 = 8u;
const OFF_DECALS: u32 = 16u;
const OFF_REFLECTION_PROBES: u32 = 32u;
const OFF_IRRADIANCE_VOLUMES: u32 = 64u;
const OFF_SURFACE_LAYERS: u32 = 128u;
const OFF_TRANSMISSION: u32 = 256u;
const OFF_PACK_MATERIALS: u32 = 512u;
const OFF_WATERSIDE: u32 = 1024u;
const OFF_CAUSTICS: u32 = 2048u;
const OFF_CLOUD_SHADOWS: u32 = 4096u;
const OFF_SUN_SHADOWS: u32 = 8192u;
const OFF_DEBUG_VIEWS: u32 = 16384u;
const OFF_REALISTIC_LIGHTING: u32 = 32768u;
const OFF_CLASSIC_LIGHTING: u32 = 65536u;
const OFF_LIGHT_GRID: u32 = 131072u;
const OFF_OUTLINES: u32 = 262144u;
const OFF_PHYSICAL_SKY: u32 = 524288u;
const OFF_CLASSIC_SKY: u32 = 1048576u;
const OFF_AIR: u32 = 2097152u;
const OFF_DISTANCE_FOG: u32 = 4194304u;
const OFF_VOLUMETRIC_FOG: u32 = 8388608u;
const OFF_SURFACE_MAPS: u32 = 16777216u;
const OFF_ALPHA_MASK: u32 = 33554432u;
const OFF_MOTION_VECTORS: u32 = 67108864u;
const OFF_SCRIPT_MATERIALS: u32 = 134217728u;
const OFF_DYNAMIC_GI: u32 = 268435456u;
const OFF_WEATHER: u32 = 536870912u;
const OFF_SCREEN_GI: u32 = 1073741824u;
const OFF_INLINE_GI: u32 = 2147483648u;

fn world_has(feature: u32) -> bool {
    return (WORLD_OFF & feature) == 0u;
}

fn realistic_lighting_on() -> bool {
    if !world_has(OFF_REALISTIC_LIGHTING) {
        return false;
    }
    return !world_has(OFF_CLASSIC_LIGHTING) || camera.lighting_params.x > 0.5;
}
