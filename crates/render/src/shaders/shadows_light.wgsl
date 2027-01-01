@group(0) @binding(1) var t_shadow: texture_depth_2d_array;
@group(0) @binding(2) var s_shadow: sampler_comparison;
@group(0) @binding(9) var t_point_shadows: texture_depth_cube_array;
@group(0) @binding(10) var s_point_shadows: sampler_comparison;
@group(0) @binding(12) var t_projected_shadows: texture_depth_2d_array;
@group(0) @binding(13) var s_projected_shadows: sampler_comparison;
@group(0) @binding(18) var s_shadow_point: sampler;

fn point_shadow_size() -> f32 {
    return max(f32(textureDimensions(t_point_shadows).x), 1.0);
}

const MESH_RELIEF: vec2<f32> = vec2<f32>(0.02, 0.04);

fn point_contact(
    visibility: f32,
    world_pos: vec3<f32>,
    normal: vec3<f32>,
    smooth_normal: vec3<f32>,
    sphere: MeshSphere,
    light_pos: vec3<f32>,
    range: f32,
    slot: f32,
    shadow_near: f32,
) -> f32 {
    let bend = length(cross(normal, smooth_normal));
    let flatness = select(1.0 - smoothstep(0.01, 0.05, bend), 0.0, sphere.radius > 0.0);
    if slot < 1.0 || visibility <= 0.0 { return visibility; }
    let ray = world_pos - light_pos;
    let size = abs(ray);
    let major = max(max(size.x, size.y), size.z);
    if major <= 0.014 || major >= range { return visibility; }
    var right = vec3<f32>(1.0, 0.0, 0.0);
    var down = vec3<f32>(0.0, -1.0, 0.0);
    var out = vec3<f32>(0.0);
    if size.x >= max(size.y, size.z) {
        out.x = sign(ray.x);
        right = vec3<f32>(0.0, 0.0, -out.x);
    } else if size.y >= size.z {
        out.y = sign(ray.y);
        down = vec3<f32>(0.0, 0.0, out.y);
    } else {
        out.z = sign(ray.z);
        right.x = out.z;
    }
    let near = clamp(shadow_near, 0.014, range - 0.014);
    let proj_a = range / (range - near);
    let proj_b = proj_a * near;
    let resolution = point_shadow_size();
    let place = vec2<f32>(dot(ray, right), dot(ray, down)) / major;
    let depth_step = 2.0 * proj_b / (major * resolution);
    let axes = mat3x3<f32>(right, -down, out);
    let to_light = -place * vec2<f32>(1.0, -1.0);
    let face = normal * axes;
    let facing = dot(to_light, face.xy) - face.z;
    let smooth_face = smooth_normal * axes;
    let gradient = receiver_gradient(face.xy, depth_step, facing);
    let round = round_plane(
        sphere, depth_step, proj_b / (major * major), 1.0 / major,
        facing, smooth_face.xy, dot(to_light, smooth_face.xy) - smooth_face.z, to_light,
    );
    let bias = max(2e-7, 0.05 * (depth_step + length(gradient)));
    let receiver = proj_a - proj_b / major - bias;
    let centre = (place * 0.5 + 0.5) * resolution;
    let base = clamp(floor(centre - 0.5), vec2<f32>(1.0), vec2<f32>(resolution - 3.0));
    var depths: array<vec4<f32>, 4>;
    var lit: array<vec4<f32>, 4>;
    var blocked = 0.0;
    var blocker = 0.0;
    for (var i = 0u; i < 4u; i++) {
        let corner = base + 2.0 * vec2<f32>(f32(i & 1u), f32(i >> 1u));
        let across = corner * (2.0 / resolution) - 1.0;
        depths[i] = textureGather(
            t_point_shadows, s_shadow_point, out + right * across.x + down * across.y, i32(slot - 1.0),
        );
        let x = corner.x - centre.x + GATHER_X;
        let y = corner.y - centre.y + GATHER_Y;
        let own = min(x * gradient.x + y * gradient.y, vec4<f32>(0.0));
        let surface = receiver + min(own, round.depth + x * round.gradient.x + y * round.gradient.y);
        let weights = contact_weights(x, y);
        let ended = (depths[i] > surface + 2.0 * bias) & (depths[i] < vec4<f32>(receiver));
        let shut = select(vec4<f32>(0.0), weights, depths[i] < surface);
        lit[i] = select(weights - shut, vec4<f32>(0.0), ended);
        blocked += dot(shut, vec4<f32>(1.0));
        blocker += dot(shut, depths[i]);
    }
    if blocked <= 0.0 { return visibility; }
    blocker /= blocked;
    var open = 0.0;
    for (var i = 0u; i < 4u; i++) {
        open += dot(lit[i], select(vec4<f32>(0.0), vec4<f32>(1.0), depths[i] >= vec4<f32>(blocker)));
    }
    let gap = major - proj_b / (proj_a - blocker);
    let texels = gap * resolution / (2.0 * major);
    let cosine = clamp(-dot(ray, normal) / length(ray), 0.05, 1.0);
    let trusted = mix(smoothstep(MESH_RELIEF.x, MESH_RELIEF.y, gap), 1.0, flatness);
    let close = trusted * (1.0 - smoothstep(3.0, 5.0, texels * cosine));
    return mix(visibility, min(visibility, open / (open + blocked)), close);
}

fn point_shadow(
    world_pos: vec3<f32>,
    normal: vec3<f32>,
    smooth_normal: vec3<f32>,
    sphere: MeshSphere,
    light_pos: vec3<f32>,
    range: f32,
    slot: f32,
    shadow_near: f32,
    rotation: vec2<f32>,
    source_radius: f32,
    soft: bool,
) -> f32 {
    if slot < 1.0 { return 1.0; }
    let ray = world_pos - light_pos;
    let major = max(max(abs(ray.x), abs(ray.y)), abs(ray.z));
    if major <= 0.014 || major >= range { return 1.0; }
    let near = clamp(shadow_near, 0.014, range - 0.014);
    let cube_index = i32(slot - 1.0);

    let ray_len = length(ray);
    let direction = ray / max(ray_len, 1e-6);
    let helper = select(
        vec3<f32>(0.0, 1.0, 0.0),
        vec3<f32>(1.0, 0.0, 0.0),
        abs(direction.y) > 0.95,
    );
    let tangent = normalize(cross(helper, direction));
    let bitangent = cross(direction, tangent);
    let softness = clamp(camera.lighting_params.y, 0.0, 1.0);
    let resolution = max(f32(textureDimensions(t_point_shadows).x), 1.0);
    let inv_resolution = 1.0 / resolution;
    let texel_radius = 1.5 * inv_resolution;
    let texel_world = 2.0 * major * inv_resolution;
    let cosine = select(1.0, clamp(-dot(direction, normal), 0.05, 1.0), dot(normal, normal) > 0.5);
    let slope = sqrt(1.0 - cosine * cosine) / cosine;
    let bias_world = max(0.0001, texel_world * (0.35 + 0.5 * slope));
    let centre = textureSampleLevel(t_point_shadows, s_shadow_point, ray, cube_index, 0);
    let span = range - near;
    let inv_span = 1.0 / span;
    let proj_a = range * inv_span;
    let proj_b = proj_a * near;
    let centre_major = range * near / max(range - centre * span, 1e-4);
    let smooth_facing = -dot(direction, smooth_normal);
    let lifted = ends_early(sphere, -dot(direction, normal), smooth_facing);
    let exit = round_exit(sphere, smooth_facing, 1.0);
    let round_ray = ray - direction * (exit.along * sphere.radius);
    let round_normal = smooth_normal * sqrt(1.0 - sphere.short) - direction * exit.along;
    var centre_receiver = major;
    if lifted {
        centre_receiver = min(major, point_receiver_major(ray, round_ray, round_normal));
    }
    let centre_blocked = centre_major < centre_receiver - bias_world;

    var physical_radius = source_radius / max(major, 0.014);
    if soft && source_radius > 0.0 {
        let search = clamp(source_radius / max(major, 0.014), texel_radius, 0.25);
        var blockers = select(0.0, 1.0, centre_blocked);
        var blocker_distance = centre_major * blockers;
        for (var index = 0u; index < 8u; index += 1u) {
            let rotated = turned(shadow_disc(index), rotation) * search;
            let sample_ray = ray + (tangent * rotated.x + bitangent * rotated.y) * ray_len;
            var sample_major = point_receiver_major(sample_ray, ray, normal);
            if lifted {
                sample_major = min(sample_major, point_receiver_major(sample_ray, round_ray, round_normal));
            }
            let stored = textureSampleLevel(t_point_shadows, s_shadow_point, sample_ray, cube_index, 0);
            let stored_major = range * near / max(range - stored * span, 1e-4);
            if stored_major < sample_major - bias_world {
                blockers += 1.0;
                blocker_distance += stored_major;
            }
        }
        if blockers < 0.5 {
            return 1.0;
        }
        let blocker = blocker_distance / blockers;
        physical_radius = source_radius * max(major - blocker, 0.0) / max(blocker * major, 1e-3);
    }
    let emitter_radius = softness * 0.35 * near / max(major, near);
    var angular_radius = clamp(
        max(texel_radius, max(emitter_radius, physical_radius)),
        texel_radius,
        0.25,
    );
    if centre_blocked {
        let reach = max(0.5 * (major - centre_major) * cosine / max(ray_len, 1e-6), texel_radius);
        angular_radius = min(angular_radius, reach);
    }

    let narrow = angular_radius <= 3.0 * texel_radius;
    var visibility = 0.0;
    for (var index = 0u; index < 16u; index += 1u) {
        let rotated = turned(shadow_disc(rim_first(index)), rotation) * angular_radius;
        let sample_ray = ray + (tangent * rotated.x + bitangent * rotated.y) * ray_len;
        var sample_major = point_receiver_major(sample_ray, ray, normal);
        if lifted {
            sample_major = min(sample_major, point_receiver_major(sample_ray, round_ray, round_normal));
        }
        sample_major = max(sample_major - bias_world, near);
        visibility += textureSampleCompareLevel(
            t_point_shadows,
            s_point_shadows,
            sample_ray,
            cube_index,
            proj_a - proj_b / sample_major,
        );
        if narrow && index == 3u && visibility == select(4.0, 0.0, centre_blocked) {
            return visibility * 0.25;
        }
    }
    return visibility * 0.0625;
}

fn projected_local_shadow(
    world_pos: vec3<f32>,
    normal: vec3<f32>,
    smooth_normal: vec3<f32>,
    sphere: MeshSphere,
    slot: f32,
    light_index: u32,
    angle: f32,
    soft: bool,
) -> f32 {
    let light = t_local_lights.lights[light_index];
    let layers = clamp(u32(round(light.data[3].w)), 1u, 4u);
    let resolution = f32(textureDimensions(t_projected_shadows).x);
    let source = select(0.0, light.extra.x, soft);
    let softness = clamp(camera.lighting_params.y, 0.0, 1.0);
    let depth_scale = light.axis.w;
    let pixel = pixel_size(world_pos);
    var visibility = 0.0;
    for (var i = 0u; i < layers; i++) {
        let layer = u32(-slot - 1.0) + i;
        let matrix = camera.local_shadow_matrices[layer];
        let clip = matrix * vec4<f32>(world_pos, 1.0);
        if clip.w <= 0.0 || clip.z <= 0.0 || clip.z >= clip.w || any(abs(clip.xy) >= vec2<f32>(clip.w)) {
            visibility += 1.0;
            continue;
        }
        let ndc = clip.xy / clip.w;
        let uv = ndc * vec2<f32>(0.5, -0.5) + 0.5;
        let edge = min(0.5 - abs(uv.x - 0.5), 0.5 - abs(uv.y - 0.5)) * resolution;
        if edge <= 1.5 {
            visibility += 1.0;
            continue;
        }
        let scale = length(vec3<f32>(matrix[0].x, matrix[1].x, matrix[2].x));
        let focal = 0.5 * scale * resolution;
        let n = matrix * vec4<f32>(normal, 0.0);
        let axes = n.xy / scale;
        let facing = -n.w - dot(ndc, axes) / scale;
        let depth_step = depth_scale / (clip.w * focal);
        let gradient = receiver_gradient(axes, depth_step, facing);
        let smooth_n = matrix * vec4<f32>(smooth_normal, 0.0);
        let smooth_axes = smooth_n.xy / scale;
        let smooth_facing = -smooth_n.w - dot(ndc, smooth_axes) / scale;
        let depth_per_metre = depth_scale / (clip.w * clip.w);
        let plane = ReceiverPlane(
            gradient,
            fold_rise(sphere.fold, sphere.relief, depth_step, depth_per_metre, 1.0 / clip.w, facing, smooth_facing),
            round_plane(
                sphere, depth_step, depth_per_metre, 1.0 / clip.w,
                facing, smooth_axes, smooth_facing, -ndc / scale,
            ),
        );
        let bias = max(2e-7, 0.2 * (depth_step + length(gradient)));
        let filter_params = ShadowFilter(
            source * focal / depth_scale,
            source * focal / clip.w,
            0.75 + softness,
            min(SHADOW_FILTER_RADIUS, edge - 1.0),
            layers > 1u,
            clip.w > focal * pixel * max(facing, 0.1),
        );
        let sample = filtered_shadow(
            t_projected_shadows, s_projected_shadows, uv, layer, clip.z / clip.w - bias,
            plane, filter_params, angle,
        );
        visibility += mix(1.0, sample, smoothstep(1.5, 3.0, edge));
    }
    return visibility / f32(layers);
}

struct ShadowFilter {
    texels_per_depth: f32,
    search_radius: f32,
    fixed_radius: f32,
    limit: f32,
    area: bool,
    stairs: bool,
}

fn pixel_size(world_pos: vec3<f32>) -> f32 {
    let matrix = camera.view_proj;
    let w = (matrix * vec4<f32>(world_pos, 1.0)).w;
    return temporal.pixel.y * w / length(vec3<f32>(matrix[0].y, matrix[1].y, matrix[2].y));
}

fn receiver_gradient(axes: vec2<f32>, step: f32, facing: f32) -> vec2<f32> {
    if facing <= 0.0 {
        return vec2<f32>(0.0);
    }
    return axes * vec2<f32>(1.0, -1.0) * (step / max(facing, 0.001));
}

const SHADOW_DISC: array<vec2<f32>, 8> = array<vec2<f32>, 8>(
    vec2<f32>(0.2450166, 0.0496673),
    vec2<f32>(-0.2339645, 0.3643633),
    vec2<f32>(-0.3289655, -0.4519753),
    vec2<f32>(0.6394862, -0.1689893),
    vec2<f32>(-0.0841692, 0.7452621),
    vec2<f32>(-0.7341986, -0.3852953),
    vec2<f32>(0.6796236, -0.5921247),
    vec2<f32>(0.3282680, 0.9109007),
);

fn shadow_disc(index: u32) -> vec2<f32> {
    let offset = SHADOW_DISC[index & 7u];
    return select(offset, -offset, index >= 8u);
}

fn rim_first(index: u32) -> u32 {
    return 7u - (index >> 1u) + 8u * (index & 1u);
}

struct FoldRise {
    per_texel: f32,
    most: f32,
}

fn fold_rise(
    fold: f32,
    relief: f32,
    step: f32,
    depth_per_metre: f32,
    nearness: f32,
    facing: f32,
    smooth_facing: f32,
) -> FoldRise {
    let toward = clamp(facing, 0.05, 1.0);
    let folded = toward - fold * sqrt(1.0 - toward * toward);
    let height = relief * depth_per_metre;
    let per_texel = fold * step / (toward * max(folded, 0.025));
    let metres = min(relief + 4.0 * step / depth_per_metre, 2.0 * relief)
        / max(smooth_facing, 0.25);
    let reach = metres * depth_per_metre / max(1.0 - metres * nearness, 0.1);
    return FoldRise(
        per_texel * (1.0 - smoothstep(0.25 * height, 0.5 * height, step)),
        reach * smoothstep(0.0, 0.025, smooth_facing),
    );
}

fn ends_early(sphere: MeshSphere, facing: f32, smooth_facing: f32) -> bool {
    return sphere.radius > 0.0 && facing <= 0.0 && smooth_facing > 0.0;
}

struct RoundExit {
    along: f32,
    facing: f32,
}

fn round_exit(sphere: MeshSphere, smooth_facing: f32, scale: f32) -> RoundExit {
    let inside = smooth_facing * sqrt(1.0 - sphere.short);
    let facing = sqrt(inside * inside + scale * sphere.short);
    return RoundExit((facing - inside) / scale, facing);
}

struct RoundPlane {
    depth: f32,
    gradient: vec2<f32>,
}

fn round_plane(
    sphere: MeshSphere,
    step: f32,
    depth_per_metre: f32,
    nearness: f32,
    facing: f32,
    smooth_axes: vec2<f32>,
    smooth_facing: f32,
    to_light: vec2<f32>,
) -> RoundPlane {
    if !ends_early(sphere, facing, smooth_facing) {
        return RoundPlane(1.0, vec2<f32>(0.0));
    }
    let exit = round_exit(sphere, smooth_facing, 1.0 + dot(to_light, to_light));
    let lift = exit.along * sphere.radius;
    return RoundPlane(
        -lift * depth_per_metre / max(1.0 - lift * nearness, 0.1),
        receiver_gradient(smooth_axes * sqrt(1.0 - sphere.short) + to_light * exit.along, step, exit.facing),
    );
}

struct ReceiverPlane {
    gradient: vec2<f32>,
    fold: FoldRise,
    round: RoundPlane,
}

fn blocker_gaps(
    depths: vec4<f32>,
    x: vec4<f32>,
    y: vec4<f32>,
    receiver: f32,
    plane: ReceiverPlane,
) -> vec4<f32> {
    let rise = plane.fold;
    let own = min(x * plane.gradient.x + y * plane.gradient.y, vec4<f32>(0.0));
    let across = sqrt(x * x + y * y);
    let folded = min(rise.per_texel * across, max(vec4<f32>(rise.most) + own, vec4<f32>(0.0)));
    let round = plane.round.depth + x * plane.round.gradient.x + y * plane.round.gradient.y;
    return max(receiver + min(own - folded, round) - depths, vec4<f32>(0.0));
}

fn receiver_depth(receiver: f32, plane: ReceiverPlane, offset: vec2<f32>) -> f32 {
    let rise = plane.fold;
    let across = length(offset);
    let slope = min(dot(plane.gradient, offset), 0.0);
    let own = slope - min(rise.per_texel * across, max(rise.most + slope, 0.0));
    return receiver + min(own, plane.round.depth + dot(plane.round.gradient, offset));
}

fn contact_weights(x: vec4<f32>, y: vec4<f32>) -> vec4<f32> {
    let falloff = max(1.0 - 0.25 * x * x, vec4<f32>(0.0)) * max(1.0 - 0.25 * y * y, vec4<f32>(0.0));
    return falloff * falloff * falloff;
}

const GATHER_X: vec4<f32> = vec4<f32>(-0.5, 0.5, 0.5, -0.5);
const GATHER_Y: vec4<f32> = vec4<f32>(0.5, 0.5, -0.5, -0.5);

const EDGE_WINDOW: f32 = 1.79;
const EDGE_RAMP: f32 = 1.45;

fn straightened_edge(
    shadow_map: texture_depth_2d_array,
    centre: vec2<f32>,
    layer: u32,
    receiver: f32,
    plane: ReceiverPlane,
    contact: f32,
    inner: u32,
) -> f32 {
    let inv_resolution = 1.0 / f32(textureDimensions(shadow_map).x);
    let base = floor(centre - 0.5);
    var blocked = vec3<f32>(0.0);
    var total = vec3<f32>(0.0);
    for (var i = 0u; i < 16u; i++) {
        let block = vec2<u32>(i & 3u, i >> 2u);
        let corner = base + 2.0 * vec2<f32>(block) - 2.0;
        let x = corner.x - centre.x + GATHER_X;
        let y = corner.y - centre.y + GATHER_Y;
        let weights = max(1.0 - 0.0625 * x * x, vec4<f32>(0.0)) * max(1.0 - 0.0625 * y * y, vec4<f32>(0.0));
        var stands: vec4<bool>;
        let middle = block - vec2<u32>(1u);
        if all(middle < vec2<u32>(2u)) {
            stands = ((vec4<u32>(inner >> (4u * (middle.x + 2u * middle.y))) >> vec4<u32>(0u, 1u, 2u, 3u))
                & vec4<u32>(1u)) != vec4<u32>(0u);
        } else {
            let depths = textureGather(shadow_map, s_shadow_point, corner * inv_resolution, i32(layer));
            stands = blocker_gaps(depths, x, y, receiver, plane) > vec4<f32>(0.0);
        }
        let shut = select(vec4<f32>(0.0), weights, stands);
        blocked += vec3<f32>(dot(shut, x), dot(shut, y), dot(shut, vec4<f32>(1.0)));
        total += vec3<f32>(dot(weights, x), dot(weights, y), dot(weights, vec4<f32>(1.0)));
    }
    let share = clamp(blocked.z / total.z, 1e-4, 1.0 - 1e-4);
    let lean = length(blocked.xy - share * total.xy) / total.z;
    let edge = lean / (EDGE_WINDOW * 1.6 * share * (1.0 - share));
    let inside = EDGE_WINDOW * 0.6 * log(share / (1.0 - share));
    let straight = 1.0 - smoothstep(-EDGE_RAMP, EDGE_RAMP, inside);
    return mix(contact, straight, smoothstep(0.6, 0.9, edge));
}

fn filtered_shadow(
    shadow_map: texture_depth_2d_array,
    comparison: sampler_comparison,
    uv: vec2<f32>,
    layer: u32,
    receiver: f32,
    plane: ReceiverPlane,
    params: ShadowFilter,
    angle: f32,
) -> f32 {
    let resolution = f32(textureDimensions(shadow_map).x);
    let inv_resolution = 1.0 / resolution;
    let centre = uv * resolution;
    let base = floor(centre - 0.5);
    var blocked = 0.0;
    var weight = 0.0;
    var separation = 0.0;
    var inner = 0u;
    for (var i = 0u; i < 4u; i++) {
        let corner = base + 2.0 * vec2<f32>(f32(i & 1u), f32(i >> 1u));
        let depths = textureGather(shadow_map, s_shadow_point, corner * inv_resolution, i32(layer));
        let d = corner - centre;
        let x = d.x + GATHER_X;
        let y = d.y + GATHER_Y;
        let gaps = blocker_gaps(depths, x, y, receiver, plane);
        let weights = contact_weights(x, y);
        weight += dot(weights, vec4<f32>(1.0));
        let stands = gaps > vec4<f32>(0.0);
        blocked += dot(weights, select(vec4<f32>(0.0), vec4<f32>(1.0), stands));
        separation += dot(weights, gaps);
        inner |= dot(select(vec4<u32>(0u), vec4<u32>(1u, 2u, 4u, 8u), stands), vec4<u32>(1u)) << (4u * i);
    }
    var contact = 1.0 - blocked / weight;
    let stride = select(1u, 2u, params.area);
    let first = select(0u, layer & 1u, params.area);
    var radius = params.fixed_radius;
    if params.texels_per_depth > 0.0 {
        let search = min(params.search_radius, params.limit);
        if search > 2.0 {
            let search_turn = angle * smoothstep(2.5, 5.0, search);
            let search_rot = vec2<f32>(cos(search_turn), sin(search_turn));
            for (var i = first; i < 8u; i += stride) {
                let offset = turned(shadow_disc(i), search_rot) * search;
                let texel = floor(centre + offset) + 0.5;
                let depth = textureSampleLevel(
                    shadow_map, s_shadow_point, texel * inv_resolution, i32(layer), 0,
                );
                let delta = texel - centre;
                let gap = receiver_depth(receiver, plane, delta) - depth;
                let reach = gap * params.texels_per_depth;
                let contribution = smoothstep(0.0, 1.0, reach - length(delta));
                separation += gap * contribution;
                blocked += contribution;
            }
        }
        radius = separation * params.texels_per_depth / max(blocked, 1e-4);
    }
    radius = min(radius, params.limit);
    if params.stairs && radius < 2.25 && contact > 0.0 && contact < 1.0 {
        contact = straightened_edge(shadow_map, centre, layer, receiver, plane, contact, inner);
    }
    if radius <= 1.25 {
        return contact;
    }

    let bias = dot(abs(plane.gradient) + abs(plane.round.gradient), vec2<f32>(1.0));
    let turn = angle * smoothstep(2.5, 5.0, radius);
    let rotation = vec2<f32>(cos(turn), sin(turn));
    let narrow = radius <= 2.5;
    let taps = 16u / stride;
    let rim = 7u - (stride - 1u) * (1u - first);
    var visibility = 0.0;
    for (var i = 0u; i < taps; i += 1u) {
        let tap = rim - (i >> 1u) * stride + 8u * (i & 1u);
        let offset = turned(shadow_disc(tap), rotation) * radius;
        let depth = receiver_depth(receiver, plane, offset) - bias;
        visibility += textureSampleCompareLevel(
            shadow_map, comparison, uv + offset * inv_resolution, i32(layer), depth,
        );
        if narrow && i == 3u && visibility == 4.0 * contact && (contact == 0.0 || contact == 1.0) {
            return contact;
        }
    }
    return mix(contact, visibility * f32(stride) * 0.0625, smoothstep(1.25, 2.25, radius));
}

fn sun_thickness(position: vec3<f32>) -> f32 {
    for (var cascade = 0u; cascade < CASCADE_COUNT; cascade++) {
        if cascade == FAR_CASCADE && !far_cascade_on() {
            break;
        }
        let projected_h = camera.cascade_view_proj[cascade] * vec4<f32>(position, 1.0);
        let projected = projected_h.xyz / projected_h.w;
        let uv = vec2<f32>(projected.x * 0.5 + 0.5, 0.5 - projected.y * 0.5);
        if projected.z <= 0.0 || projected.z >= 1.0
            || any(uv < vec2<f32>(0.002)) || any(uv > vec2<f32>(0.998)) {
            continue;
        }
        let geometry = cascade_geometry(cascade);
        let texel = geometry.texel * geometry.to_uv;
        var nearest = 1.0;
        for (var tap = 0u; tap < 4u; tap += 1u) {
            let offset = (vec2<f32>(f32(tap & 1u), f32(tap >> 1u)) - vec2<f32>(0.5)) * texel * 1.5;
            nearest = min(nearest, textureSampleLevel(
                t_shadow,
                s_shadow_point,
                uv + offset,
                i32(cascade),
                0,
            ));
        }
        return max(projected.z - nearest, 0.0) * geometry.depth_range;
    }
    return -1.0;
}

fn local_thickness(position: vec3<f32>, local: mat4x4<f32>, normal: vec3<f32>) -> f32 {
    let slot = local[3].y;
    let range = max(local[3].x, 0.001);
    if slot > 0.0 {
        let ray = position - local[0].xyz;
        let magnitude = abs(ray);
        let major = max(max(magnitude.x, magnitude.y), magnitude.z);
        if major <= 0.014 || major >= range {
            return -1.0;
        }
        let near = clamp(local[3].w, 0.014, range - 0.014);
        var axis = vec3<f32>(sign(ray.x), 0.0, 0.0);
        var across_u = vec3<f32>(0.0, 1.0, 0.0);
        var across_v = vec3<f32>(0.0, 0.0, 1.0);
        if magnitude.y > magnitude.x && magnitude.y >= magnitude.z {
            axis = vec3<f32>(0.0, sign(ray.y), 0.0);
            across_u = vec3<f32>(1.0, 0.0, 0.0);
        } else if magnitude.z > magnitude.x && magnitude.z > magnitude.y {
            axis = vec3<f32>(0.0, 0.0, sign(ray.z));
            across_u = vec3<f32>(1.0, 0.0, 0.0);
            across_v = vec3<f32>(0.0, 1.0, 0.0);
        }
        let resolution = f32(textureDimensions(t_point_shadows).x);
        let face = vec2<f32>(dot(ray, across_u), dot(ray, across_v)) / major;
        let texel = (face * 0.5 + 0.5) * resolution - 0.5;
        let base = floor(texel);
        let blend = texel - base;
        let length_ray = length(ray);
        let to_plane = dot(ray, normal);
        let slack = 2.0 * length_ray / resolution;
        var sum = 0.0;
        var total = 0.0;
        for (var tap = 0u; tap < 4u; tap += 1u) {
            let corner = vec2<f32>(f32(tap & 1u), f32(tap >> 1u));
            let centre = (base + corner + vec2<f32>(0.5)) / resolution * 2.0 - vec2<f32>(1.0);
            let direction = normalize(axis + across_u * centre.x + across_v * centre.y);
            let stored = textureSampleLevel(t_point_shadows, s_shadow_point, direction, i32(slot - 1.0), 0);
            let stored_major = range * near / max(range - stored * (range - near), 1e-4);
            let stored_distance = stored_major
                / max(max(abs(direction.x), abs(direction.y)), abs(direction.z));
            let receiver = local_receiver_distance(direction, length_ray, to_plane, normal);
            let crossed = receiver - stored_distance;
            if crossed < -slack {
                continue;
            }
            let weight = select(1.0 - blend.x, blend.x, corner.x > 0.5)
                * select(1.0 - blend.y, blend.y, corner.y > 0.5);
            sum += max(crossed, 0.0) * weight;
            total += weight;
        }
        return select(0.0, sum / max(total, 1e-6), total > 1e-4);
    }
    if slot < 0.0 && local[0].w < 1.5 {
        let layer = u32(-slot - 1.0);
        let matrix = camera.local_shadow_matrices[layer];
        let at = matrix * vec4<f32>(position, 1.0);
        if at.w <= 0.0 {
            return -1.0;
        }
        let projected = at.xyz / at.w;
        let uv = vec2<f32>(projected.x * 0.5 + 0.5, 0.5 - projected.y * 0.5);
        if projected.z <= 0.0 || projected.z >= 1.0 || any(uv <= vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0)) {
            return -1.0;
        }
        let origin = local[0].xyz + normalize(local[2].xyz) * 0.03;
        let centre_clip = matrix * vec4<f32>(origin, 1.0);
        let offset = position - origin;
        let length_ray = length(offset);
        let to_plane = dot(offset, normal);
        let row_x = vec3<f32>(matrix[0].x, matrix[1].x, matrix[2].x);
        let row_y = vec3<f32>(matrix[0].y, matrix[1].y, matrix[2].y);
        let row_w = vec3<f32>(matrix[0].w, matrix[1].w, matrix[2].w);
        let resolution = f32(textureDimensions(t_projected_shadows).x);
        let texel = uv * resolution - vec2<f32>(0.5);
        let base = floor(texel);
        let blend = texel - base;
        let slack = 2.0 * length_ray / resolution;
        var sum = 0.0;
        var total = 0.0;
        for (var tap = 0u; tap < 4u; tap += 1u) {
            let corner = vec2<f32>(f32(tap & 1u), f32(tap >> 1u));
            let centre_uv = (base + corner + vec2<f32>(0.5)) / resolution;
            let ndc = vec2<f32>(centre_uv.x * 2.0 - 1.0, 1.0 - centre_uv.y * 2.0);
            var direction = normalize(cross(row_x - ndc.x * row_w, row_y - ndc.y * row_w));
            direction = select(direction, -direction, dot(direction, offset) < 0.0);
            let receiver = local_receiver_distance(direction, length_ray, to_plane, normal);
            let point = matrix * vec4<f32>(origin + direction * receiver, 1.0);
            let stored = textureSampleLevel(t_projected_shadows, s_shadow_point, centre_uv, i32(layer), 0);
            let along = (centre_clip.z - stored * centre_clip.w)
                / (stored * (point.w - centre_clip.w) - (point.z - centre_clip.z));
            let crossed = (1.0 - along) * receiver;
            if crossed < -slack {
                continue;
            }
            let weight = select(1.0 - blend.x, blend.x, corner.x > 0.5)
                * select(1.0 - blend.y, blend.y, corner.y > 0.5);
            sum += max(crossed, 0.0) * weight;
            total += weight;
        }
        return select(0.0, sum / max(total, 1e-6), total > 1e-4);
    }
    return -1.0;
}

fn cascade_index(world_pos: vec3<f32>, world_normal: vec3<f32>) -> u32 {
    for (var cascade = 0u; cascade < CASCADE_COUNT; cascade++) {
        if cascade == FAR_CASCADE && !far_cascade_on() {
            break;
        }
        if cascade_place(world_pos, cascade).inside {
            return cascade;
        }
    }
    return CASCADE_COUNT;
}

struct CascadePlace {
    projected: vec3<f32>,
    edge: f32,
    limit: f32,
    inside: bool,
}

fn cascade_place(world_pos: vec3<f32>, cascade: u32) -> CascadePlace {
    let projected_h = camera.cascade_view_proj[cascade] * vec4<f32>(world_pos, 1.0);
    let projected = projected_h.xyz / projected_h.w;
    let uv = vec2<f32>(projected.x * 0.5 + 0.5, 0.5 - projected.y * 0.5);
    var limit = SHADOW_FILTER_RADIUS;
    if cascade == 0u {
        limit = max(SHADOW_FILTER_RADIUS, 0.08 / cascade_geometry(0u).texel);
    }
    let margin = (limit + 1.0) / max(camera.camera_pos.w, 1.0);
    let held = projected.z > 0.0 && projected.z < 1.0
        && all(uv >= vec2<f32>(margin)) && all(uv <= vec2<f32>(1.0 - margin));
    let fit = camera.cascade_blend[cascade];
    let usable = max(1.0 - 2.0 * margin, 1e-3);
    let relative = select(projected.xy / usable, (projected.xy - fit.xy) * fit.z, fit.z > 0.0);
    let edge = max(abs(relative.x), abs(relative.y));
    return CascadePlace(projected, edge, limit, held && edge < 1.0);
}

fn cascade_visibility(
    place: CascadePlace,
    world_pos: vec3<f32>,
    world_normal: vec3<f32>,
    smooth_normal: vec3<f32>,
    sphere: MeshSphere,
    cascade: u32,
    angle: f32,
) -> f32 {
    let projected = place.projected;
    let uv = vec2<f32>(projected.x * 0.5 + 0.5, 0.5 - projected.y * 0.5);
    let geometry = cascade_geometry(cascade);
    let n = (camera.cascade_view_proj[cascade] * vec4<f32>(world_normal, 0.0)).xyz;
    let ndotl = -n.z * geometry.depth_range;
    let axes = n.xy / (2.0 * geometry.to_uv);
    let depth_step = geometry.texel / geometry.depth_range;
    let gradient = receiver_gradient(axes, depth_step, ndotl);
    var fold = FoldRise(0.0, 0.0);
    var round = RoundPlane(1.0, vec2<f32>(0.0));
    if sphere.fold > 0.0 || sphere.radius > 0.0 {
        let smooth_n = (camera.cascade_view_proj[cascade] * vec4<f32>(smooth_normal, 0.0)).xyz;
        let smooth_ndotl = -smooth_n.z * geometry.depth_range;
        if sphere.fold > 0.0 {
            fold = fold_rise(sphere.fold, sphere.relief, depth_step, 1.0 / geometry.depth_range, 0.0, ndotl, smooth_ndotl);
        }
        if sphere.radius > 0.0 {
            let smooth_axes = smooth_n.xy / (2.0 * geometry.to_uv);
            round = round_plane(
                sphere, depth_step, 1.0 / geometry.depth_range, 0.0,
                ndotl, smooth_axes, smooth_ndotl, vec2<f32>(0.0),
            );
        }
    }
    let plane = ReceiverPlane(gradient, fold, round);
    let bias = max(2e-7, 0.2 * geometry.texel / (max(abs(ndotl), 0.1) * geometry.depth_range));
    let receiver = projected.z - bias;
    let scale = sun_shadow_tangent() / geometry.texel;
    let params = ShadowFilter(
        select(0.0, scale * geometry.depth_range, screen_has(FRAME_SOFT_SUN_SHADOWS)),
        SUN_BLOCKER_REACH * scale,
        0.25 * scale,
        place.limit,
        false,
        geometry.texel > pixel_size(world_pos) * max(ndotl, 0.1),
    );
    return filtered_shadow(
        t_shadow, s_shadow, uv, cascade, receiver, plane, params, angle,
    );
}

fn cascade_shadow(
    world_pos: vec3<f32>,
    world_normal: vec3<f32>,
    smooth_normal: vec3<f32>,
    sphere: MeshSphere,
    pixel: vec2<f32>,
) -> f32 {
    let angle = shadow_dither_angle(pixel);
    var lit = 0.0;
    var remaining = 1.0;
    for (var cascade = 0u; cascade < FAR_CASCADE; cascade++) {
        let place = cascade_place(world_pos, cascade);
        if !place.inside {
            continue;
        }
        let blend = smoothstep(select(0.80, 0.65, cascade == 0u), 1.0, place.edge);
        if blend < 1.0 {
            lit += remaining * (1.0 - blend)
                * cascade_visibility(place, world_pos, world_normal, smooth_normal, sphere, cascade, angle);
        }
        remaining *= blend;
        if remaining <= 0.0 {
            break;
        }
    }
    let found = remaining < 1.0;
    let visibility = select(1.0, lit / max(1.0 - remaining, 1e-6), found);

    let range = max(camera.local_meta.y, 1.0);
    let distance_to_camera = distance(camera.camera_pos.xyz, world_pos);
    let fade = select(1.0, smoothstep(range * 0.8, range, distance_to_camera), found);
    if fade <= 0.0 || !far_cascade_on() {
        return mix(visibility, 1.0, fade);
    }
    var far_visibility = 1.0;
    let far = cascade_place(world_pos, FAR_CASCADE);
    if far.inside {
        let sample = cascade_visibility(far, world_pos, world_normal, smooth_normal, sphere, FAR_CASCADE, angle);
        far_visibility = mix(sample, 1.0, smoothstep(0.90, 1.0, far.edge));
    }
    return mix(visibility, far_visibility, fade);
}

fn sun_shadow(
    world_pos: vec3<f32>,
    world_normal: vec3<f32>,
    smooth_normal: vec3<f32>,
    sphere: MeshSphere,
    pixel: vec2<f32>,
) -> f32 {
    if !world_has(OFF_SUN_SHADOWS) || camera.ambient.a < 0.5 {
        return 1.0;
    }
    return cascade_shadow(world_pos, world_normal, smooth_normal, sphere, pixel);
}

fn sun_shadow_water(world_pos: vec3<f32>, world_normal: vec3<f32>, pixel: vec2<f32>) -> f32 {
    if !world_has(OFF_SUN_SHADOWS) || camera.ambient.a < 0.5 || camera.camera_pos.w < 1.0 {
        return 1.0;
    }
    let inv_res = 1.0 / max(camera.camera_pos.w, 1.0);
    for (var cascade = 0u; cascade < CASCADE_COUNT; cascade++) {
        if cascade == FAR_CASCADE && !far_cascade_on() {
            break;
        }
        let matrix = camera.cascade_view_proj[cascade];
        let projected_h = matrix * vec4<f32>(world_pos, 1.0);
        if projected_h.w <= 0.0 {
            continue;
        }
        let projected = projected_h.xyz / projected_h.w;
        let uv = vec2<f32>(projected.x * 0.5 + 0.5, 0.5 - projected.y * 0.5);
        if projected.z <= 0.0 || projected.z >= 1.0
            || any(uv < vec2<f32>(0.004)) || any(uv > vec2<f32>(0.996)) {
            continue;
        }
        let geometry = cascade_geometry(cascade);
        let ndotl = max(abs((matrix * vec4<f32>(world_normal, 0.0)).z * geometry.depth_range), 0.15);
        let bias = (0.0084 + geometry.texel * (1.2 + 0.6 / ndotl)) / geometry.depth_range;
        let ref_depth = projected.z - bias;
        if cascade >= 4u {
            return textureSampleCompareLevel(t_shadow, s_shadow, uv, i32(cascade), ref_depth);
        }
        let angle = shadow_dither_angle(pixel);
        let rot = vec2<f32>(cos(angle), sin(angle));
        let radius = clamp(sun_shadow_tangent() / geometry.texel * 0.45, 0.75, 2.5) * inv_res;
        var vis = 0.0;
        for (var i = 0u; i < 4u; i++) {
            let offset = turned(shadow_disc(i * 2u + 1u), rot) * radius;
            vis += textureSampleCompareLevel(t_shadow, s_shadow, uv + offset, i32(cascade), ref_depth);
        }
        return vis * 0.25;
    }
    return 1.0;
}

fn sun_shadow_in_cascades(world_pos: vec3<f32>) -> f32 {
    if !world_has(OFF_SUN_SHADOWS) || camera.ambient.a < 0.5 || camera.camera_pos.w < 1.0 {
        return -1.0;
    }
    for (var cascade = 0u; cascade < CASCADE_COUNT; cascade++) {
        if cascade == FAR_CASCADE && !far_cascade_on() {
            break;
        }
        let matrix = camera.cascade_view_proj[cascade];
        if all(matrix[0].xyz == vec3<f32>(0.0)) {
            continue;
        }
        let projected_h = matrix * vec4<f32>(world_pos, 1.0);
        if projected_h.w <= 0.0 {
            continue;
        }
        let projected = projected_h.xyz / projected_h.w;
        let uv = vec2<f32>(projected.x * 0.5 + 0.5, 0.5 - projected.y * 0.5);
        if projected.z <= 0.0 || projected.z >= 1.0
            || any(uv < vec2<f32>(0.002)) || any(uv > vec2<f32>(0.998)) {
            continue;
        }
        let geometry = cascade_geometry(cascade);
        let bias_world = 0.0084 + geometry.texel * 1.55;
        return textureSampleCompareLevel(
            t_shadow,
            s_shadow,
            uv,
            i32(cascade),
            projected.z - bias_world / geometry.depth_range,
        );
    }
    return -1.0;
}

fn sun_shadow_fast(world_pos: vec3<f32>, footprint: f32) -> f32 {
    if !world_has(OFF_SUN_SHADOWS) || camera.ambient.a < 0.5 || camera.camera_pos.w < 1.0 {
        return 1.0;
    }
    var chosen = -1;
    var chosen_uv = vec2<f32>(0.0);
    var chosen_depth = 0.0;
    for (var cascade = 0u; cascade < CASCADE_COUNT; cascade++) {
        if cascade == FAR_CASCADE && !far_cascade_on() {
            break;
        }
        let matrix = camera.cascade_view_proj[cascade];
        if all(matrix[0].xyz == vec3<f32>(0.0)) {
            continue;
        }
        let projected_h = matrix * vec4<f32>(world_pos, 1.0);
        if projected_h.w <= 0.0 {
            continue;
        }
        let projected = projected_h.xyz / projected_h.w;
        let uv = vec2<f32>(projected.x * 0.5 + 0.5, 0.5 - projected.y * 0.5);
        if projected.z <= 0.0 || projected.z >= 1.0
            || any(uv < vec2<f32>(0.002)) || any(uv > vec2<f32>(0.998)) {
            continue;
        }
        let geometry = cascade_geometry(cascade);
        let bias_world = 0.0084 + geometry.texel * 1.55;
        chosen = i32(cascade);
        chosen_uv = uv;
        chosen_depth = projected.z - bias_world / geometry.depth_range;
        if geometry.texel >= footprint {
            break;
        }
    }
    if chosen < 0 {
        return 1.0;
    }
    return textureSampleCompareLevel(t_shadow, s_shadow, chosen_uv, chosen, chosen_depth);
}

fn point_shadow_fast(world_pos: vec3<f32>, light_pos: vec3<f32>, range: f32, slot: f32, shadow_near: f32) -> f32 {
    if slot < 1.0 { return 1.0; }
    let ray = world_pos - light_pos;
    let major = max(max(abs(ray.x), abs(ray.y)), abs(ray.z));
    if major <= 0.014 || major >= range { return 1.0; }
    let near = clamp(shadow_near, 0.014, range - 0.014);
    let projected = range / (range - near)
        - (range * near) / ((range - near) * max(major - 0.02, near));
    return textureSampleCompareLevel(
        t_point_shadows,
        s_point_shadows,
        ray,
        i32(slot - 1.0),
        projected,
    );
}

fn projected_local_shadow_fast(world_pos: vec3<f32>, slot: f32, light_index: u32) -> f32 {
    let base_layer = u32(-slot - 1.0);
    let local = t_local_lights.lights[light_index].data;
    let count = select(1u, min(max(u32(round(local[3].w)), 1u), 4u), local[0].w > 1.5);
    var visibility = 0.0;
    for (var s = 0u; s < count; s += 1u) {
        let layer = base_layer + s;
        let shadow_pos = camera.local_shadow_matrices[layer] * vec4<f32>(world_pos, 1.0);
        if shadow_pos.w <= 0.0 {
            visibility += 1.0;
            continue;
        }
        let projected = shadow_pos.xyz / shadow_pos.w;
        let uv = vec2<f32>(projected.x * 0.5 + 0.5, 0.5 - projected.y * 0.5);
        if projected.z <= 0.0 || projected.z >= 1.0
            || any(uv <= vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0)) {
            visibility += 1.0;
            continue;
        }
        let scale = t_local_lights.lights[light_index].axis.w;
        let bias = max(2e-7, scale * 0.02 / (shadow_pos.w * max(shadow_pos.w - 0.02, 0.001)));
        visibility += textureSampleCompareLevel(
            t_projected_shadows,
            s_projected_shadows,
            uv,
            i32(layer),
            projected.z - bias,
        );
    }
    return visibility / f32(count);
}

fn sun_transmission(
    position: vec3<f32>,
    n: vec3<f32>,
    view: vec3<f32>,
    sun: vec3<f32>,
    layers: SurfaceLayers,
) -> vec3<f32> {
    if layers.subsurface <= 0.0 || !world_has(OFF_SUN_SHADOWS) || camera.ambient.a < 0.5
        || dot(n, sun) > 0.15 {
        return vec3<f32>(0.0);
    }
    return subsurface_through(sun_thickness(position), n, view, sun, layers);
}
