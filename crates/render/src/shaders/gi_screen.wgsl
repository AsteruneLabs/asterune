struct ScreenGiParams {
    ndc_to_world: mat4x4<f32>,
    history_view_proj: mat4x4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    shape: vec4<f32>,
    gather: vec4<f32>,
    history: vec4<f32>,
}

@group(0) @binding(4) var s_environment: sampler;

@group(1) @binding(0) var<uniform> params: ScreenGiParams;
@group(1) @binding(1) var gi_screen_light_out: texture_storage_2d<rgba16float, write>;
@group(1) @binding(2) var gi_screen_dir_out: texture_storage_2d_array<rgba8unorm, write>;

const SLOPE_STEP: f32 = 0.12;

fn gi_screen_world_at(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec4<f32>(screen_ndc(uv), depth, 1.0);
    let world = params.ndc_to_world * ndc;
    return world.xyz / world.w;
}

struct GiCascadeScreen {
    light: vec4<f32>,
    beside: vec4<f32>,
    above: vec4<f32>,
    sh_dir: vec3<f32>,
    valid: bool,
}

fn gi_tile_texel(direction: vec3<f32>) -> vec2<f32> {
    return vec2<f32>(1.0) + (gi_oct_encode(direction) * 0.5 + 0.5) * GI_INTERIOR;
}

fn write_nothing(pixel: vec2<i32>) {
    textureStore(gi_screen_light_out, pixel, vec4<f32>(0.0));
    textureStore(gi_screen_dir_out, pixel, 0, vec4<f32>(0.5, 0.5, 0.5, 0.0));
    textureStore(gi_screen_dir_out, pixel, 1, vec4<f32>(0.5));
    textureStore(gi_screen_dir_out, pixel, 2, vec4<f32>(0.5));
    textureStore(gi_screen_dir_out, pixel, 3, vec4<f32>(0.5));
}

fn gi_cascade_screen(
    c: u32,
    world_pos: vec3<f32>,
    n: vec3<f32>,
    n_beside: vec3<f32>,
    n_above: vec3<f32>,
    to_eye: vec3<f32>,
) -> GiCascadeScreen {
    var result = GiCascadeScreen(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), vec3<f32>(0.0), false);
    let spacing = gi_probe_spacing(c);
    let p = world_pos + n * (0.2 * spacing) + to_eye * (0.3 * spacing);
    let g = p / spacing - vec3<f32>(0.5);
    let base = floor(g);
    let alpha = g - base;
    let low = gi.cascades[c].probe_base.xyz;
    let high = low + vec3<i32>(gi.probes.xyz) - vec3<i32>(1);
    let inv_irradiance_size = 1.0 / vec2<f32>(textureDimensions(t_gi_irradiance));
    let inv_visibility_size = 1.0 / vec2<f32>(textureDimensions(t_gi_visibility));
    let size = vec3<i32>(gi.probes.xyz);
    let base_k = vec3<i32>(base);
    let wrapped_base = vec3<i32>(gi_wrap(base_k.x, size.x), gi_wrap(base_k.y, size.y), gi_wrap(base_k.z, size.z));
    let first_slot = c * gi_probe_count();
    let normal_texel = gi_tile_texel(n);
    let beside_texel = gi_tile_texel(n_beside);
    let above_texel = gi_tile_texel(n_above);
    let nearest_corner = gi_nearest_corner(alpha);
    var sum = vec4<f32>(0.0);
    var beside = vec4<f32>(0.0);
    var above = vec4<f32>(0.0);
    var sh_sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var i = 0u; i < 8u; i += 1u) {
        let corner = i ^ nearest_corner;
        let step = vec3<i32>(i32(corner & 1u), i32((corner >> 1u) & 1u), i32((corner >> 2u) & 1u));
        let offset = vec3<f32>(step);
        let k = base_k + step;
        if any(k < low) || any(k > high) {
            continue;
        }
        let tri = mix(vec3<f32>(1.0) - alpha, alpha, offset);
        let near = tri.x * tri.y * tri.z;
        let stepped = wrapped_base + step;
        let wrapped = vec3<u32>(select(stepped, stepped - size, stepped >= size));
        let slot = first_slot + (wrapped.z * gi.probes.y + wrapped.y) * gi.probes.x + wrapped.x;
        let state = gi_probe_states[slot];
        if state.w < 0.5 {
            continue;
        }
        let probe = gi_probe_position(c, k) + state.xyz;
        let to_probe = probe - p;
        let distance = max(length(to_probe), 1e-4);
        let direction = to_probe / distance;
        let wrap = (dot(direction, n) + 1.0) * 0.5;
        var weight = wrap * wrap + 0.02;
        if gi_crushed_weight(weight) * near < total * GI_WEIGHT_SHARE {
            continue;
        }
        let vis_oct = gi_oct_encode(-direction) * 0.5 + 0.5;
        let vis_uv = (gi_vis_tile_origin(slot) + vec2<f32>(1.0) + vis_oct * GI_VIS_INTERIOR) * inv_visibility_size;
        let moments = textureSampleLevel(
            t_gi_visibility,
            s_environment,
            vis_uv,
            0.0,
        ).xy;
        let variance = abs(moments.y - moments.x * moments.x);
        let slack = gi_visibility_slack(c, variance);
        if distance > moments.x + slack {
            let difference = distance - moments.x - slack;
            let chebyshev = variance / max(variance + difference * difference, 1e-6);
            let seen = chebyshev * chebyshev * chebyshev;
            let behind_by = clamp(moments.x / distance, 0.0, 1.0);
            let near_miss = behind_by * behind_by;
            weight *= max(seen, 0.02 * near_miss * near_miss);
        }
        weight = gi_crushed_weight(max(weight, 1e-6)) * near;
        if weight < total * GI_WEIGHT_SHARE {
            continue;
        }
        let tile = gi_tile_origin(slot);
        sum += weight
            * textureSampleLevel(t_gi_irradiance, s_environment, (tile + normal_texel) * inv_irradiance_size, 0.0);
        beside += weight
            * textureSampleLevel(t_gi_irradiance, s_environment, (tile + beside_texel) * inv_irradiance_size, 0.0);
        above += weight
            * textureSampleLevel(t_gi_irradiance, s_environment, (tile + above_texel) * inv_irradiance_size, 0.0);
        let probe_sh = gi_probe_states[gi_probe_sh_slot(slot)].xyz;
        sh_sum += probe_sh * weight;
        total += weight;
    }
    if total > 0.0 {
        result.light = sum / total;
        result.beside = beside / total;
        result.above = above / total;
        result.sh_dir = sh_sum / total;
        result.valid = true;
    }
    return result;
}

@compute @workgroup_size(8, 8, 1)
fn gather_gi(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(gi_screen_light_out);
    if any(id.xy >= size) {
        return;
    }
    let output_pixel = vec2<i32>(id.xy);
    if !gi_on() || camera.effects.y > 0.5 {
        write_nothing(output_pixel);
        return;
    }
    let depth_size = textureDimensions(t_screen_depth);
    let pixel = gathered_texel(vec2<i32>(id.xy), vec2<i32>(depth_size));
    let depth = screen_depth_texel(pixel);
    let uv = (vec2<f32>(pixel) + 0.5) / vec2<f32>(depth_size);
    let local = (uv - camera.viewport.xy) / max(camera.viewport.zw, vec2<f32>(1e-6));
    if depth <= 0.0 || depth >= 1.0 || any(local < vec2<f32>(0.0)) || any(local > vec2<f32>(1.0)) {
        write_nothing(output_pixel);
        return;
    }
    let stride = vec2<i32>(2);
    let depth_left = screen_depth_texel(pixel + vec2<i32>(-stride.x, 0));
    let depth_right = screen_depth_texel(pixel + vec2<i32>(stride.x, 0));
    let depth_top = screen_depth_texel(pixel + vec2<i32>(0, -stride.y));
    let depth_bottom = screen_depth_texel(pixel + vec2<i32>(0, stride.y));
    let eye = camera.camera_pos.xyz;
    let d1 = camera.projection.y - camera.projection.x;
    let ray_00 = gi_screen_world_at(vec2<f32>(0.0, 0.0), d1) - eye;
    let ray_dx = gi_screen_world_at(vec2<f32>(1.0, 0.0), d1) - eye - ray_00;
    let ray_dy = gi_screen_world_at(vec2<f32>(0.0, 1.0), d1) - eye - ray_00;
    let pos_rel = (ray_00 + ray_dx * uv.x + ray_dy * uv.y) * screen_linear_depth(depth);
    let position = eye + pos_rel;
    let view = normalize(-pos_rel);
    let texel = vec2<f32>(stride) / vec2<f32>(depth_size);
    let right_rel = (ray_00 + ray_dx * (uv.x + texel.x) + ray_dy * uv.y) * screen_linear_depth(depth_right);
    let left_rel = (ray_00 + ray_dx * (uv.x - texel.x) + ray_dy * uv.y) * screen_linear_depth(depth_left);
    let down_rel = (ray_00 + ray_dx * uv.x + ray_dy * (uv.y + texel.y)) * screen_linear_depth(depth_bottom);
    let up_rel = (ray_00 + ray_dx * uv.x + ray_dy * (uv.y - texel.y)) * screen_linear_depth(depth_top);
    let dx = surface_step(pos_rel - left_rel, right_rel - pos_rel, pixel.x, i32(depth_size.x));
    let dy = surface_step(pos_rel - up_rel, down_rel - pos_rel, pixel.y, i32(depth_size.y));
    let cross_n = cross(dy, dx);
    var normal = select(view, normalize(cross_n), dot(cross_n, cross_n) > 1e-12);
    if dot(normal, view) < 0.0 {
        normal = -normal;
    }

    let axes = gi_facing_axes();
    let facing = gi_facing(axes, normal);
    let n_beside = gi_facing_normal(axes, facing + vec2<f32>(SLOPE_STEP, 0.0));
    let n_above = gi_facing_normal(axes, facing + vec2<f32>(0.0, SLOPE_STEP));

    var remaining = 1.0;
    var light_sum = vec4<f32>(0.0);
    var beside_sum = vec4<f32>(0.0);
    var above_sum = vec4<f32>(0.0);
    var sh_sum = vec3<f32>(0.0);
    for (var c = 0u; c < gi_cascade_count(); c += 1u) {
        let reach = gi_cascade_weight(c, position);
        if reach <= 0.0 {
            continue;
        }
        let sampled = gi_cascade_screen(c, position, normal, n_beside, n_above, view);
        if !sampled.valid {
            continue;
        }
        let w = reach * remaining;
        light_sum += sampled.light * w;
        beside_sum += sampled.beside * w;
        above_sum += sampled.above * w;
        sh_sum += sampled.sh_dir * w;
        remaining -= w;
        if remaining <= 0.001 {
            break;
        }
    }
    let weight = 1.0 - remaining;
    if weight <= 0.0 {
        write_nothing(output_pixel);
        return;
    }
    let light = light_sum / weight;
    var r = sh_sum / weight;
    let r_len = length(r);
    if r_len > 0.75 {
        r *= 0.75 / r_len;
    }
    let base = without_direction(light, r, normal);
    let scale = vec4<f32>(1.0 / SLOPE_STEP) / max(base, vec4<f32>(1e-4));
    let slope_x = (without_direction(beside_sum / weight, r, n_beside) - base) * scale;
    let slope_y = (without_direction(above_sum / weight, r, n_above) - base) * scale;
    let kept = unpack4x8unorm(pack4x8unorm(vec4<f32>(facing / (2.0 * GI_FACING_RANGE) + 0.5, 0.5, 0.5)));
    let rounding = (kept.xy - 0.5) * 2.0 * GI_FACING_RANGE - facing;
    let kept_base = base * max(1.0 + slope_x * rounding.x + slope_y * rounding.y, vec4<f32>(0.5));
    textureStore(gi_screen_light_out, output_pixel, kept_base);
    textureStore(gi_screen_dir_out, output_pixel, 0, vec4<f32>(r * 0.5 + 0.5, weight));
    textureStore(gi_screen_dir_out, output_pixel, 1, slope_x / (2.0 * GI_SLOPE_RANGE) + 0.5);
    textureStore(gi_screen_dir_out, output_pixel, 2, slope_y / (2.0 * GI_SLOPE_RANGE) + 0.5);
    textureStore(gi_screen_dir_out, output_pixel, 3, kept);
}

fn without_direction(light: vec4<f32>, r: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
    return vec4<f32>(light.rgb / max(1.0 + dot(r, n), 0.25), light.a);
}
