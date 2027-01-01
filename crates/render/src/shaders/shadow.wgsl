struct Cascade {
    view_proj: mat4x4<f32>,
}


@group(0) @binding(0) var<uniform> cascade: Cascade;

@group(1) @binding(1) var shadow_color: texture_2d<f32>;
@group(1) @binding(2) var shadow_sampler: sampler;

struct ShadowVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) texture_word: u32,
    @location(2) alpha: f32,
    @location(3) @interpolate(flat) coverage: u32,
    @location(4) @interpolate(flat) origin: vec2<f32>,
}

@vertex
fn vs_main(
    @location(0) position: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(15) color: vec4<f32>,
) -> ShadowVertex {
    var out: ShadowVertex;
    out.position = cascade.view_proj * mesh.model * vec4<f32>(position, 1.0);
    out.uv = uv * mesh.uv_scale;
    out.texture_word = mesh.use_texture;
    out.alpha = mesh.base_color.a * color.a;
    return out;
}

@fragment
fn fs_mask(in: ShadowVertex) {
    let size = vec2<f32>(textureDimensions(shadow_color));
    let across = dpdx(in.uv) * size;
    let down = dpdy(in.uv) * size;
    let level = 0.5 * log2(max(max(dot(across, across), dot(down, down)), 1e-8));
    if (in.coverage & 0x80000000u) != 0u {
        let pixel = in.position.xy - in.origin;
        let noise = fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
        if !entity_coverage(in.coverage, noise) { discard; }
    }
    let maps = in.texture_word >> 1u;
    if ((maps >> 6u) & 3u) == 2u {
        var alpha = in.alpha;
        if (in.texture_word & 1u) != 0u {
            alpha *= textureSampleLevel(shadow_color, shadow_sampler, in.uv, level).a;
        }
        let footprint = max(length(across), length(down));
        if alpha < cutout_threshold(maps, footprint, in.uv, 0.0) { discard; }
    }
}

@vertex
fn vs_static(
    @location(0) position: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) model_0: vec4<f32>,
    @location(4) model_1: vec4<f32>,
    @location(5) model_2: vec4<f32>,
    @location(6) model_3: vec4<f32>,
    @location(7) base_color: vec4<f32>,
    @location(8) part_params: vec4<f32>,
    @location(9) part_meta: vec4<u32>,
    @location(15) color: vec4<f32>,
) -> ShadowVertex {
    let model = mat4x4<f32>(model_0, model_1, model_2, model_3);
    var out: ShadowVertex;
    out.position = cascade.view_proj * model * vec4<f32>(position, 1.0);
    out.uv = uv * part_params.xy;
    out.texture_word = part_meta.x;
    out.coverage = part_meta.w;
    out.origin = round(cascade.view_proj[3].xy * vec2<f32>(0.5, -0.5) * part_params.z);
    out.alpha = base_color.a * color.a;
    return out;
}
