@group(1) @binding(1) var t_diffuse: texture_2d<f32>;
@group(1) @binding(2) var s_diffuse: sampler;

struct VertIn {
    @location(0) position: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(15) color: vec4<f32>,
}

struct VertOut {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) base_color: vec4<f32>,
    @location(2) @interpolate(flat) part_meta: vec4<u32>,
    @location(3) uv: vec2<f32>,
}

@vertex
fn vs_main(in: VertIn) -> VertOut {
    var out: VertOut;
    let world_position = mesh.model * vec4<f32>(in.position, 1.0);
    out.clip_position = camera.view_proj * world_position;
    out.world_position = world_position.xyz;
    out.base_color = mesh.base_color * in.color;
    out.part_meta = vec4<u32>(mesh.use_texture, mesh.surface_style, mesh.material, mesh.surface_types);
    out.uv = in.uv * mesh.uv_scale;
    return out;
}

struct StaticVertIn {
    @location(0) position: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(15) color: vec4<f32>,
    @location(3) model_0: vec4<f32>,
    @location(4) model_1: vec4<f32>,
    @location(5) model_2: vec4<f32>,
    @location(6) model_3: vec4<f32>,
    @location(7) base_color: vec4<f32>,
    @location(8) part_params: vec4<f32>,
    @location(9) part_meta: vec4<u32>,
}

@vertex
fn vs_static(in: StaticVertIn) -> VertOut {
    var out: VertOut;
    let model = mat4x4<f32>(in.model_0, in.model_1, in.model_2, in.model_3);
    let world_position = model * vec4<f32>(in.position, 1.0);
    out.clip_position = camera.view_proj * world_position;
    out.world_position = world_position.xyz;
    out.base_color = in.base_color * in.color;
    out.part_meta = in.part_meta;
    out.uv = in.uv * in.part_params.xy;
    return out;
}

@fragment
fn fs_main(in: VertOut) -> @location(0) vec4<f32> {
    let dx = texture_gradient(dpdx(in.uv));
    let dy = texture_gradient(dpdy(in.uv));
    var color = in.base_color.rgb;
    var alpha = in.base_color.a;
    let maps = in.part_meta.x >> 1u;
    let mode = (maps >> 6u) & 3u;
    if (in.part_meta.x & 1u) != 0u {
        let texel = textureSampleGrad(t_diffuse, s_diffuse, in.uv, dx, dy);
        color *= texel.rgb;
        if mode >= 2u || (mode == 0u && alpha < 0.999) {
            alpha *= texel.a;
        }
    }
    if mode == 2u {
        let size = vec2<f32>(textureDimensions(t_diffuse));
        let footprint = max(length(dx * size), length(dy * size));
        if alpha < cutout_threshold(maps, footprint, in.uv, 0.0) { discard; }
        alpha = 1.0;
    }
    if (in.part_meta.z & 0xffu) != 2u {
        return vec4<f32>(0.0, 0.0, 0.0, alpha);
    }
    let visible_alpha = alpha * atmosphere_visibility(in.world_position);
    return vec4<f32>(color * visible_alpha, visible_alpha);
}
