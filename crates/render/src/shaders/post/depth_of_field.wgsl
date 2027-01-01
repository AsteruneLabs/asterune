struct DofUniforms {
    inv_view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
    focus: vec4<f32>,
    params: vec4<f32>,
    world: vec4<f32>,
    translucent: vec4<f32>,
}

@group(0) @binding(0) var t_source: texture_2d<f32>;
@group(0) @binding(1) var s_source: sampler;
@group(0) @binding(2) var<uniform> dof: DofUniforms;
@group(0) @binding(3) var t_depth: texture_depth_multisampled_2d;
@group(0) @binding(4) var t_sharp: texture_2d<f32>;
@group(0) @binding(5) var t_translucent: texture_2d<f32>;

struct Out { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32> }

@vertex fn vs_main(@builtin(vertex_index) index: u32) -> Out {
    var positions = array<vec2<f32>, 3>(vec2(-1.0, -3.0), vec2(3.0, 1.0), vec2(-1.0, 1.0));
    var out: Out;
    out.position = vec4(positions[index], 0.0, 1.0);
    out.uv = out.position.xy * vec2(0.5, -0.5) + 0.5;
    return out;
}

fn nearest_depth(pixel: vec2<i32>) -> f32 {
    let size = vec2<i32>(textureDimensions(t_depth));
    let clamped = clamp(pixel, vec2<i32>(0), size - vec2<i32>(1));
    var depth = 0.0;
    for (var sample = 0; sample < SCENE_SAMPLES; sample += 1) {
        depth = max(depth, textureLoad(t_depth, clamped, sample));
    }
    return depth;
}

fn world_distance(depth: f32, uv: vec2<f32>) -> f32 {
    if depth <= 0.000001 { return 100000.0; }
    let clip = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), depth, 1.0);
    let world_h = dof.inv_view_proj * clip;
    let world = world_h.xyz / max(abs(world_h.w), 0.000001);
    return distance(world, dof.camera_pos.xyz);
}

fn view_ray_stretch(uv: vec2<f32>) -> f32 {
    let near_h = dof.inv_view_proj * vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 1.0, 1.0);
    let axis_h = dof.inv_view_proj * vec4<f32>(0.0, 0.0, 1.0, 1.0);
    let ray = near_h.xyz / near_h.w - dof.camera_pos.xyz;
    let axis = axis_h.xyz / axis_h.w - dof.camera_pos.xyz;
    return length(ray) * length(axis) / max(dot(ray, axis), 1e-6);
}

fn subject_distance(full: vec2<i32>, uv: vec2<f32>) -> f32 {
    let surface = world_distance(nearest_depth(full), uv);
    if dof.translucent.x < 0.5 {
        return surface;
    }
    let size = vec2<i32>(textureDimensions(t_translucent));
    let along_axis = textureLoad(t_translucent, clamp(full, vec2<i32>(0), size - vec2<i32>(1)), 0).r;
    if along_axis >= 65000.0 {
        return surface;
    }
    return min(surface, along_axis * view_ray_stretch(uv));
}

fn circle_of_confusion(distance_to_camera: f32) -> f32 {
    let focus = dof.focus.x;
    let in_focus = max(dof.focus.y, 0.001);
    let offset = distance_to_camera - focus;
    let outside = abs(offset) - in_focus;
    if outside <= 0.0 { return 0.0; }
    let ramp = clamp(outside / (in_focus * 2.0), 0.0, 1.0);
    let eased = ramp * ramp * (3.0 - 2.0 * ramp);
    let intensity = select(dof.focus.w, dof.focus.z, offset < 0.0);
    return sign(offset) * eased * intensity * dof.params.x;
}

@fragment fn fs_prefilter(in: Out) -> @location(0) vec4<f32> {
    let full = vec2<i32>((in.uv * dof.world.xy + dof.world.zw) * vec2<f32>(textureDimensions(t_depth)));
    let coc = circle_of_confusion(subject_distance(full, in.uv));
    let color = textureSample(t_source, s_source, in.uv).rgb;
    return vec4<f32>(color, coc);
}

const GOLDEN_COS: f32 = -0.73736888;
const GOLDEN_SIN: f32 = 0.67549029;
const GOLDEN_ROT: mat2x2<f32> = mat2x2<f32>(GOLDEN_COS, GOLDEN_SIN, -GOLDEN_SIN, GOLDEN_COS);

/// Bokeh gather adapted from Godot's `bokeh_dof_raster.glsl` (MIT).
@fragment fn fs_gather(in: Out) -> @location(0) vec4<f32> {
    let center = textureSample(t_source, s_source, in.uv);
    let center_size = abs(center.a);
    if center_size < 0.01 && dof.focus.z <= 0.001 {
        return vec4<f32>(center.rgb, 0.0);
    }
    let texel = 1.0 / dof.params.zw;
    let step = max(dof.params.y, 0.25);
    var total = center.rgb;
    var weight = 1.0;
    var near = 0.0;
    var dir = vec2<f32>(1.0, 0.0);
    var radius = step;
    loop {
        if radius >= dof.params.x { break; }
        let sample = textureSampleLevel(t_source, s_source, in.uv + (dir * radius) * texel, 0.0);
        var size = abs(sample.a);
        if sample.a > center.a {
            size = min(size, center_size * 2.0);
        }
        let reaches = smoothstep(radius - 0.5, radius + 0.5, size);
        total += mix(total / weight, sample.rgb, reaches);
        weight += 1.0;
        if sample.a < -0.5 {
            near += reaches;
        }
        dir = GOLDEN_ROT * dir;
        radius += step / radius;
    }
    let coverage = clamp(2.0 * near / weight, 0.0, 1.0);
    return vec4<f32>(total / weight, coverage);
}

@fragment fn fs_composite(in: Out) -> @location(0) vec4<f32> {
    let sharp = textureSample(t_sharp, s_source, in.uv);
    let blurred = textureSample(t_source, s_source, in.uv);
    let full = vec2<i32>((in.uv * dof.world.xy + dof.world.zw) * vec2<f32>(textureDimensions(t_depth)));
    let coc = abs(circle_of_confusion(subject_distance(full, in.uv)));
    let own = clamp(coc / max(dof.params.x, 0.001) * 2.0, 0.0, 1.0);
    let mixed = max(own, blurred.a);
    return vec4<f32>(mix(sharp.rgb, blurred.rgb, mixed), sharp.a);
}
