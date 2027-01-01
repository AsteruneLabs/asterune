struct DiffusionUniforms {
    inv_view_proj: mat4x4<f32>,
    camera: vec4<f32>,
    display: vec4<f32>,
    world: vec4<f32>,
}

@group(0) @binding(0) var input_texture: texture_2d<f32>;
@group(0) @binding(1) var input_sampler: sampler;
@group(0) @binding(2) var<uniform> diffusion: DiffusionUniforms;
@group(0) @binding(3) var scene_texture: texture_2d<f32>;
@group(0) @binding(4) var t_depth: texture_depth_multisampled_2d;
@group(0) @binding(5) var volumetric_fog_volume: texture_3d<f32>;

fn volumetric_fog_active() -> bool {
    return atmosphere.fog.y > 0.5;
}

fn volumetric_fog(direction: vec3<f32>, distance: f32) -> vec4<f32> {
    let clip = atmosphere.fog_ray_to_clip * vec4<f32>(direction, 1.0);
    if clip.w <= 0.0 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let ndc = clip.xy / clip.w;
    let uv = clamp(vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5), vec2<f32>(0.0), vec2<f32>(1.0));
    let reach = max(atmosphere.fog.x, 1e-3);
    let slices = f32(textureDimensions(volumetric_fog_volume).z);
    let index = fog_coordinate(distance, reach) * slices - 1.0;
    let w = (max(index, 0.0) + 0.5) / slices;
    let value = textureSampleLevel(volumetric_fog_volume, input_sampler, vec3<f32>(uv, w), 0.0);
    let first = fog_distance(1.0 / slices, reach);
    let fade = clamp(distance / first, 0.0, 1.0);
    return vec4<f32>(value.rgb * fade, mix(1.0, value.a, fade));
}

fn fog_layer_skylight() -> vec3<f32> {
    return vec3<f32>(0.0);
}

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

fn scattered_share(uv: vec2<f32>) -> f32 {
    let local = (uv - diffusion.display.xy) / max(diffusion.display.zw, vec2<f32>(1e-6));
    if any(local < vec2<f32>(0.0)) || any(local > vec2<f32>(1.0)) {
        return 0.0;
    }
    let size = vec2<i32>(textureDimensions(t_depth));
    let texel = clamp(
        vec2<i32>((uv * diffusion.world.xy + diffusion.world.zw) * vec2<f32>(size)),
        vec2<i32>(0),
        size - vec2<i32>(1),
    );
    var depth = 0.0;
    for (var sample = 0; sample < SCENE_SAMPLES; sample += 1) {
        depth = max(depth, textureLoad(t_depth, texel, sample));
    }
    let ndc = vec2<f32>(local.x * 2.0 - 1.0, 1.0 - local.y * 2.0);
    let near = diffusion.inv_view_proj * vec4<f32>(ndc, 1.0, 1.0);
    var view: vec3<f32>;
    var distance = 1.0e9;
    if depth > 1e-7 {
        let point = diffusion.inv_view_proj * vec4<f32>(ndc, depth, 1.0);
        let offset = point.xyz / point.w - diffusion.camera.xyz;
        distance = length(offset);
        view = offset / max(distance, 1e-4);
    } else {
        let far = diffusion.inv_view_proj * vec4<f32>(ndc, 0.0, 1.0);
        view = normalize(far.xyz * near.w - near.xyz * far.w);
    }
    return 1.0 - scene_fog_transmittance(view, distance);
}

fn clamped(color: vec3<f32>) -> vec3<f32> {
    return clamp(color, vec3<f32>(0.0), vec3<f32>(6.0e4));
}

@fragment
fn downsample_first(in: Out) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(input_texture));
    var color = textureSampleLevel(input_texture, input_sampler, in.uv, 0.0).rgb * 0.5;
    color += textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(-1.0, -1.0), 0.0).rgb * 0.125;
    color += textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(1.0, -1.0), 0.0).rgb * 0.125;
    color += textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(-1.0, 1.0), 0.0).rgb * 0.125;
    color += textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(1.0, 1.0), 0.0).rgb * 0.125;
    let share = scattered_share(in.uv);
    return vec4<f32>(clamped(color) * share, share);
}

@fragment
fn downsample(in: Out) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(input_texture));
    let a = textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(-2.0, 2.0), 0.0);
    let b = textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(0.0, 2.0), 0.0);
    let c = textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(2.0, 2.0), 0.0);
    let d = textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(-2.0, 0.0), 0.0);
    let e = textureSampleLevel(input_texture, input_sampler, in.uv, 0.0);
    let f = textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(2.0, 0.0), 0.0);
    let g = textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(-2.0, -2.0), 0.0);
    let h = textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(0.0, -2.0), 0.0);
    let i = textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(2.0, -2.0), 0.0);
    let j = textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(-1.0, 1.0), 0.0);
    let k = textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(1.0, 1.0), 0.0);
    let l = textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(-1.0, -1.0), 0.0);
    let m = textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(1.0, -1.0), 0.0);
    var sample = (a + c + g + i) * 0.03125;
    sample += (b + d + f + h) * 0.0625;
    sample += (e + j + k + l + m) * 0.125;
    return sample;
}

@fragment
fn upsample(in: Out) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(input_texture));
    var sample = textureSampleLevel(input_texture, input_sampler, in.uv, 0.0) * 0.25;
    sample += textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(0.0, 1.0), 0.0) * 0.125;
    sample += textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(-1.0, 0.0), 0.0) * 0.125;
    sample += textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(1.0, 0.0), 0.0) * 0.125;
    sample += textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(0.0, -1.0), 0.0) * 0.125;
    sample += textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(-1.0, 1.0), 0.0) * 0.0625;
    sample += textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(1.0, 1.0), 0.0) * 0.0625;
    sample += textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(-1.0, -1.0), 0.0) * 0.0625;
    sample += textureSampleLevel(input_texture, input_sampler, in.uv + texel * vec2(1.0, -1.0), 0.0) * 0.0625;
    return sample;
}

@fragment
fn composite(in: Out) -> @location(0) vec4<f32> {
    let scene = textureSampleLevel(scene_texture, input_sampler, in.uv, 0.0);
    let share = scattered_share(in.uv) * diffusion.camera.w;
    if share <= 1e-4 {
        return scene;
    }
    let spread = textureSampleLevel(input_texture, input_sampler, in.uv, 0.0);
    if spread.a <= 1e-5 {
        return scene;
    }
    return vec4<f32>(mix(scene.rgb, spread.rgb / spread.a, share), scene.a);
}
