@group(0) @binding(47) var t_transmission: texture_2d<f32>;
@group(1) @binding(1) var t_diffuse: texture_2d<f32>;
@group(1) @binding(2) var s_diffuse: sampler;
@group(1) @binding(3) var t_surface_normal: texture_2d<f32>;
@group(1) @binding(4) var t_surface_maps: texture_2d<f32>;
@group(1) @binding(5) var t_surface_emission: texture_2d<f32>;
@group(1) @binding(6) var t_previous_positions: texture_2d<f32>;

// Bit positions must match `SURFACE_*` in `render/geometry/mesh.rs`.
const SURFACE_NORMAL: u32 = 1u;
const SURFACE_ROUGHNESS: u32 = 2u;
const SURFACE_METALNESS: u32 = 4u;
const SURFACE_EMISSIVE: u32 = 8u;
const SURFACE_APPEARANCE: u32 = 16u;
const SURFACE_EMISSIVE_COLOR: u32 = 32u;
const SURFACE_OCCLUSION: u32 = 16777216u;
const SURFACE_NORMAL_RG: u32 = 33554432u;
const SURFACE_EMISSIVE_MISSING: u32 = 67108864u;

const IMPOSTOR_STYLE: u32 = 8u;

const DEBUG_VIEW_VERTEX_COLORS: u32 = 34u;
const DEBUG_VIEW_LIGHTMAP_DENSITY: u32 = 35u;

@group(0) @binding(72) var t_lightmaps: texture_2d_array<f32>;

fn lightmap_place(coordinate: vec2<f32>) -> vec3<f32> {
    if coordinate.x < 2.0 {
        return vec3<f32>(0.0, 0.0, -1.0);
    }
    let pair = floor(coordinate.x * 0.5);
    let page = pair - 1.0;
    if page >= f32(textureNumLayers(t_lightmaps)) {
        return vec3<f32>(0.0, 0.0, -1.0);
    }
    return vec3<f32>(coordinate.x - 2.0 * pair, coordinate.y, page);
}

fn lightmap_light(coordinate: vec2<f32>) -> vec4<f32> {
    let place = lightmap_place(coordinate);
    if place.z < 0.0 {
        return vec4<f32>(-1.0);
    }
    return textureSampleLevel(t_lightmaps, s_environment, place.xy, i32(place.z), 0.0);
}

fn has_colour_texture(word: u32) -> bool {
    return (word & 1u) != 0u;
}

fn surface_maps(word: u32) -> u32 {
    return word >> 1u;
}

struct VertIn {
    @location(0) position: vec3<f32>,
    @location(1) normal:   vec3<f32>,
    @location(2) uv:       vec2<f32>,
    @location(14) uv2:     vec2<f32>,
    @location(15) color:   vec4<f32>,
    @builtin(vertex_index) vertex_index: u32,
}

fn previous_object_position(in: VertIn) -> vec3<f32> {
    let row = mesh.previous_positions;
    if row == 0u {
        return in.position;
    }
    let texel = vec2<u32>(in.vertex_index % row, in.vertex_index / row);
    return textureLoad(t_previous_positions, texel, 0).xyz;
}

struct VertOut {
    clip_pos:      vec4<f32>,
    world_normal:  vec3<f32>,
    uv:            vec2<f32>,
    world_pos:     vec3<f32>,
    face_uv:       vec4<f32>,
    object_pos:    vec3<f32>,
    object_normal: vec3<f32>,
    unit_pos:      vec3<f32>,
    base_color:    vec4<f32>,
    part_params:   vec4<f32>,
    part_meta:     vec4<u32>,
    view_depth:    f32,
    current_clip:  vec4<f32>,
    previous_clip: vec4<f32>,
    object_up:     vec3<f32>,
}

struct Carried {
    // The depth prepass and opaque pass require bit-identical clip positions.
    @builtin(position) @invariant clip_pos: vec4<f32>,
    @location(0) normal:        vec4<f32>,
    @location(1) world:         vec4<f32>,
    @location(2) clips:         vec4<f32>,
    @location(3) uv_params:     vec4<f32>,
    @location(4) base_color:    vec4<f32>,
    @location(5) @interpolate(flat) part_meta: vec4<u32>,
    @location(6) face_uv:       vec4<f32>,
    @location(7) object_pos:    vec3<f32>,
    @location(8) object_normal: vec3<f32>,
    @location(9) unit_pos:      vec3<f32>,
    @location(10) object_up:    vec3<f32>,
}

fn carried(out: VertOut) -> Carried {
    return Carried(
        out.clip_pos,
        vec4<f32>(out.world_normal, out.previous_clip.w),
        vec4<f32>(out.world_pos, out.view_depth),
        vec4<f32>(out.current_clip.xy, out.previous_clip.xy),
        vec4<f32>(out.uv, out.part_params.zw),
        out.base_color,
        out.part_meta,
        out.face_uv,
        out.object_pos,
        out.object_normal,
        out.unit_pos,
        out.object_up,
    );
}

fn received(in: Carried) -> VertOut {
    var out: VertOut;
    out.clip_pos = in.clip_pos;
    out.world_normal = in.normal.xyz;
    out.uv = in.uv_params.xy;
    out.world_pos = in.world.xyz;
    out.face_uv = in.face_uv;
    out.object_pos = in.object_pos;
    out.object_normal = in.object_normal;
    out.unit_pos = in.unit_pos;
    out.base_color = in.base_color;
    out.part_params = vec4<f32>(1.0, 1.0, in.uv_params.zw);
    out.part_meta = in.part_meta;
    if world_has(OFF_ALPHA_MASK) && (in.part_meta.w & 0x80000000u) != 0u {
        if !entity_coverage(in.part_meta.w, lod_fade_noise(in.clip_pos)) { discard; }
        out.part_meta.w = 0u;
    }
    out.view_depth = in.world.w;
    out.current_clip = vec4<f32>(in.clips.xy, 0.0, in.world.w);
    out.previous_clip = vec4<f32>(in.clips.zw, 0.0, in.normal.w);
    out.object_up = in.object_up;
    return out;
}

fn world_normal(model: mat4x4<f32>, object_scale: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    let scaled = normal / max(object_scale * object_scale, vec3<f32>(1e-12));
    return normalize((model * vec4<f32>(scaled, 0.0)).xyz);
}

// Subpixel wires flicker when temporal clamping discards their history.
const THIN_PIXELS: f32 = 1.0;

fn widen_thin_scaled(
    model: mat4x4<f32>,
    position: vec3<f32>,
    world: vec4<f32>,
    object_scale: vec3<f32>,
    extent: f32,
) -> vec4<f32> {
    let pixel = temporal.pixel.y;
    if extent <= 0.0 || pixel <= 0.0 {
        return world;
    }
    let view_proj = temporal.unjittered_view_proj;
    let depth = dot(vec4<f32>(view_proj[0].w, view_proj[1].w, view_proj[2].w, view_proj[3].w), world);
    if depth <= 0.0 {
        return world;
    }
    let scale = length(vec3<f32>(view_proj[0].y, view_proj[1].y, view_proj[2].y));
    let least = THIN_PIXELS * pixel * depth / max(scale, 1e-6);
    let size = (2.0 * extent) * object_scale;
    let thin = (size > vec3<f32>(0.0)) & (size < vec3<f32>(least));
    if dot(select(vec3<f32>(0.0), vec3<f32>(1.0), thin), vec3<f32>(1.0)) < 2.0 {
        return world;
    }
    var widened = world.xyz;
    for (var axis = 0; axis < 3; axis += 1) {
        if thin[axis] {
            widened += model[axis].xyz * position[axis] * (least / size[axis] - 1.0);
        }
    }
    return vec4<f32>(widened, 1.0);
}

fn widen_thin(model: mat4x4<f32>, position: vec3<f32>, extent: f32) -> vec4<f32> {
    let world = model * vec4<f32>(position, 1.0);
    if extent <= 0.0 || temporal.pixel.y <= 0.0 {
        return world;
    }
    let object_scale = vec3<f32>(
        length(model[0].xyz),
        length(model[1].xyz),
        length(model[2].xyz),
    );
    return widen_thin_scaled(model, position, world, object_scale, extent);
}

@vertex
fn vs_main(in: VertIn) -> Carried {
    var out: VertOut;
    let object_scale = vec3<f32>(
        length(mesh.model[0].xyz),
        length(mesh.model[1].xyz),
        length(mesh.model[2].xyz),
    );
    let raw_world = mesh.model * vec4<f32>(in.position, 1.0);
    let world_pos = widen_thin_scaled(mesh.model, in.position, raw_world, object_scale, mesh.extent);
    out.clip_pos = camera.view_proj * world_pos;
    out.current_clip = temporal.unjittered_view_proj * world_pos;
    out.previous_clip = temporal.previous_view_proj
        * widen_thin(mesh.previous_model, previous_object_position(in), mesh.extent);
    out.view_depth = out.clip_pos.w;
    out.world_pos = world_pos.xyz;
    out.world_normal = world_normal(mesh.model, object_scale, in.normal);
    out.object_up = mesh.model[1].xyz / max(object_scale.y, 1e-6);
    out.uv = in.uv * mesh.uv_scale;
    out.face_uv = vec4<f32>(in.uv, in.uv2);
    out.object_pos = in.position * object_scale;
    out.object_normal = in.normal;
    out.unit_pos = in.position;
    out.base_color = vertex_tinted(mesh.base_color, in.color);
    out.part_params = vec4<f32>(
        mesh.uv_scale,
        mesh.reflectance,
        object_fade(mesh.model[3].xyz, object_scale, out.object_pos),
    );
    out.part_meta = vec4<u32>(mesh.use_texture, mesh.surface_style, mesh.material, mesh.surface_types);
    return carried(out);
}

struct StaticVertIn {
    @location(0) position: vec3<f32>,
    @location(1) normal:   vec3<f32>,
    @location(2) uv:       vec2<f32>,
    @location(3) model_0:  vec4<f32>,
    @location(4) model_1:  vec4<f32>,
    @location(5) model_2:  vec4<f32>,
    @location(6) model_3:  vec4<f32>,
    @location(7) base_color: vec4<f32>,
    @location(8) part_params: vec4<f32>,
    @location(9) part_meta: vec4<u32>,
    @location(14) uv2: vec2<f32>,
    @location(15) color: vec4<f32>,
}

fn vertex_tinted(base: vec4<f32>, color: vec4<f32>) -> vec4<f32> {
    if u32(camera.local_meta.w) == DEBUG_VIEW_VERTEX_COLORS {
        return vec4<f32>(color.rgb, base.a);
    }
    return base * color;
}

@vertex
fn vs_static(in: StaticVertIn) -> Carried {
    return carried(static_vertex(in, true));
}

fn static_vertex(in: StaticVertIn, compute_previous: bool) -> VertOut {
    var out: VertOut;
    let model = mat4x4<f32>(in.model_0, in.model_1, in.model_2, in.model_3);
    let sprite = in.part_meta.y == 4u || in.part_meta.y == 5u;
    let object_scale = vec3<f32>(length(model[0].xyz), length(model[1].xyz), length(model[2].xyz));
    var world_pos = model * vec4<f32>(in.position, 1.0);
    if !sprite {
        world_pos = widen_thin_scaled(model, in.position, world_pos, object_scale, in.part_params.w);
    }
    out.clip_pos = camera.view_proj * world_pos;
    out.current_clip = temporal.unjittered_view_proj * world_pos;
    if compute_previous {
        out.previous_clip = temporal.previous_view_proj * world_pos;
    }
    out.view_depth = out.clip_pos.w;
    out.world_pos = world_pos.xyz;
    out.world_normal = world_normal(model, object_scale, in.normal);
    out.object_up = model[1].xyz / max(object_scale.y, 1e-6);
    out.uv = select(in.uv * in.part_params.xy, in.uv, sprite);
    if sprite && in.part_meta.z != 0u {
        let grid = f32((in.part_meta.z >> 16u) & 0xffu);
        let cell = vec2<f32>(f32(in.part_meta.z & 0xffu), f32((in.part_meta.z >> 8u) & 0xffu));
        out.uv = (in.uv + cell) / grid;
    }
    out.face_uv = vec4<f32>(in.uv, in.uv2);
    out.object_pos = in.position * object_scale;
    out.object_normal = in.normal;
    out.unit_pos = in.position;
    out.base_color = vertex_tinted(in.base_color, in.color);
    out.part_params = vec4<f32>(
        in.part_params.xyz,
        object_fade(model[3].xyz, object_scale, out.object_pos),
    );
    if sprite {
        out.previous_clip = temporal.previous_view_proj
            * vec4<f32>(world_pos.xyz - in.part_params.xyz, 1.0);
        out.part_params = vec4<f32>(1.0, 1.0, 0.0, out.part_params.w);
    }
    out.part_meta = in.part_meta;
    return out;
}

fn object_fade(centre: vec3<f32>, object_scale: vec3<f32>, object_pos: vec3<f32>) -> f32 {
    let far = camera.distance.x;
    if far <= 0.0 {
        return 0.0;
    }
    let radius = max(0.5 * length(object_scale), length(object_pos));
    let nearest = distance(camera.camera_pos.xyz, centre) - radius;
    return smoothstep(camera.distance.y, far, nearest);
}

struct MovingVertIn {
    @location(0) position: vec3<f32>,
    @location(1) normal:   vec3<f32>,
    @location(2) uv:       vec2<f32>,
    @location(3) model_0:  vec4<f32>,
    @location(4) model_1:  vec4<f32>,
    @location(5) model_2:  vec4<f32>,
    @location(6) model_3:  vec4<f32>,
    @location(7) base_color: vec4<f32>,
    @location(8) part_params: vec4<f32>,
    @location(9) part_meta: vec4<u32>,
    @location(10) previous_0: vec4<f32>,
    @location(11) previous_1: vec4<f32>,
    @location(12) previous_2: vec4<f32>,
    @location(13) previous_3: vec4<f32>,
    @location(14) uv2: vec2<f32>,
    @location(15) color: vec4<f32>,
}

@vertex
fn vs_moving(in: MovingVertIn) -> Carried {
    var stat: StaticVertIn;
    stat.position = in.position;
    stat.normal = in.normal;
    stat.uv = in.uv;
    stat.uv2 = in.uv2;
    stat.color = in.color;
    stat.model_0 = in.model_0;
    stat.model_1 = in.model_1;
    stat.model_2 = in.model_2;
    stat.model_3 = in.model_3;
    stat.base_color = in.base_color;
    stat.part_params = in.part_params;
    stat.part_meta = in.part_meta;
    var out = static_vertex(stat, false);
    let previous = mat4x4<f32>(in.previous_0, in.previous_1, in.previous_2, in.previous_3);
    let prev_world = previous * vec4<f32>(in.position, 1.0);
    let prev_scale = vec3<f32>(length(previous[0].xyz), length(previous[1].xyz), length(previous[2].xyz));
    out.previous_clip = temporal.previous_view_proj
        * widen_thin_scaled(previous, in.position, prev_world, prev_scale, in.part_params.w);
    return carried(out);
}

fn face_id(normal: vec3<f32>) -> u32 {
    let axis = abs(normal);
    if axis.x >= axis.y && axis.x >= axis.z {
        return select(3u, 0u, normal.x >= 0.0);
    }
    if axis.y >= axis.z {
        return select(4u, 1u, normal.y >= 0.0);
    }
    return select(5u, 2u, normal.z >= 0.0);
}

fn outline_edge(face_uv: vec2<f32>, unit_pos: vec3<f32>, normal: vec3<f32>) -> f32 {
    let uv_edge = min(min(face_uv.x, 1.0 - face_uv.x), min(face_uv.y, 1.0 - face_uv.y));
    let axis = abs(normal);
    let p = abs(unit_pos);
    var across: f32;
    if axis.x >= axis.y && axis.x >= axis.z {
        across = max(p.y, p.z);
    } else if axis.y >= axis.z {
        across = max(p.x, p.z);
    } else {
        across = max(p.x, p.y);
    }
    return max(uv_edge, 0.5 - across);
}

fn surface_type(packed: u32, face: u32) -> u32 {
    return (packed >> (face * 4u)) & 15u;
}

fn adjacent_face(unit_pos: vec3<f32>, normal: vec3<f32>) -> u32 {
    let axis = abs(normal);
    if axis.x >= axis.y && axis.x >= axis.z {
        if abs(unit_pos.y) >= abs(unit_pos.z) { return select(4u, 1u, unit_pos.y >= 0.0); }
        return select(5u, 2u, unit_pos.z >= 0.0);
    }
    if axis.y >= axis.z {
        if abs(unit_pos.x) >= abs(unit_pos.z) { return select(3u, 0u, unit_pos.x >= 0.0); }
        return select(5u, 2u, unit_pos.z >= 0.0);
    }
    if abs(unit_pos.x) >= abs(unit_pos.y) { return select(3u, 0u, unit_pos.x >= 0.0); }
    return select(4u, 1u, unit_pos.y >= 0.0);
}

fn octahedral_encode(n: vec3<f32>) -> vec2<f32> {
    let p = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
    let folded = (vec2<f32>(1.0) - abs(p.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));
    return select(folded, p, n.z >= 0.0) * 0.5 + vec2<f32>(0.5);
}

fn pack_rgb565(color: vec3<f32>) -> u32 {
    let c = clamp(color, vec3<f32>(0.0), vec3<f32>(1.0));
    return (u32(round(c.r * 31.0)) << 11u) | (u32(round(c.g * 63.0)) << 5u) | u32(round(c.b * 31.0));
}

fn motion_vector(in: VertOut) -> vec2<f32> {
    if in.current_clip.w <= 0.0 || in.previous_clip.w <= 0.0 {
        return vec2<f32>(0.0);
    }
    let current = in.current_clip.xy / in.current_clip.w;
    let previous = in.previous_clip.xy / in.previous_clip.w;
    return (current - previous) * temporal.motion_scale.xy;
}

fn motion_out(in: VertOut) -> vec4<f32> {
    let known = in.current_clip.w > 0.0 && in.previous_clip.w > 0.0;
    return vec4<f32>(
        motion_vector(in),
        select(0.0, in.previous_clip.w, known),
        max(in.current_clip.w, 0.0),
    );
}

fn occlusion_multibounce(visibility: f32, albedo: vec3<f32>) -> vec3<f32> {
    let a = 2.0404 * albedo - vec3<f32>(0.3324);
    let b = -4.7951 * albedo + vec3<f32>(0.6417);
    let c = 2.7552 * albedo + vec3<f32>(0.6903);
    let x = vec3<f32>(visibility);
    return max(x, ((x * a + b) * x + c) * x);
}

fn normal_map_variance(normal_length: f32) -> f32 {
    let length_clamped = clamp(normal_length, 0.05, 1.0);
    return max((1.0 - length_clamped) / length_clamped - 0.01, 0.0);
}

// Filter GGX roughness using screen-space normal variance (Tokuyoshi and Kaplanyan, 2019).
fn specular_antialiased(perceptual: f32, n: vec3<f32>, map_variance: f32) -> f32 {
    let du = dpdx(n);
    let dv = dpdy(n);
    let variance = 0.15 * (dot(du, du) + dot(dv, dv));
    let kernel = min(2.0 * variance, 0.2) + min(map_variance, 0.5);
    let alpha = perceptual * perceptual;
    let widened = clamp(alpha * alpha + kernel, 0.0, 1.0);
    return clamp(sqrt(sqrt(widened)), perceptual, 1.0);
}

fn sample_mesh_texture(uv: vec2<f32>) -> vec4<f32> {
    let dx = texture_gradient(dpdx(uv));
    let dy = texture_gradient(dpdy(uv));
    return textureSampleGrad(t_diffuse, s_diffuse, uv, dx, dy);
}


fn transmission_taps() -> u32 {
    return (u32(camera.screen_space.x) >> 8u) & 15u;
}

fn refraction_lands_behind(uv: vec2<f32>, view_depth: f32) -> bool {
    if !screen_has(SCREEN_DEPTH) {
        return true;
    }
    let depth = screen_depth_nearest(uv);
    if depth <= 0.0 {
        return true;
    }
    return screen_linear_depth(depth) > view_depth * 0.98 - 0.02;
}

fn transmitted_light(
    world_pos: vec3<f32>,
    n: vec3<f32>,
    view: vec3<f32>,
    ior: f32,
    thickness: f32,
    roughness: f32,
    pixel: vec2<f32>,
    view_depth: f32,
) -> vec3<f32> {
    let eta = 1.0 / max(ior, 1.0);
    let incident = -view;
    let n_dot_i = dot(n, incident);
    let k = 1.0 - eta * eta * (1.0 - n_dot_i * n_dot_i);
    let refracted = eta * incident - (eta * n_dot_i + sqrt(max(k, 0.0))) * n;
    let exit = world_pos + refracted * thickness;
    let clip = camera.view_proj * vec4<f32>(exit, 1.0);
    let size = vec2<f32>(textureDimensions(t_transmission));
    let straight = pixel / size;
    var uv = straight;
    if clip.w > 1e-4 {
        let local = clip.xy / clip.w * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
        uv = camera.viewport.xy + local * camera.viewport.zw;
        if !refraction_lands_behind(uv, view_depth) {
            uv = straight;
        }
    }
    let transmission_roughness = roughness * clamp(ior * 2.0 - 2.0, 0.0, 1.0);
    let blur = transmission_roughness * transmission_roughness / max(view_depth, 0.05);
    let taps = transmission_taps();
    if blur * size.x < 1.0 || taps <= 1u {
        let lod = clamp(log2(max(blur * size.x, 1.0)), 0.0, 6.0);
        return textureSampleLevel(t_transmission, s_environment, uv, lod).rgb;
    }
    let lod = clamp(log2(max(blur * size.x / f32(taps), 1.0)), 0.0, 6.0);
    let aspect = size.x / size.y;
    let angle = fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))))
        * 6.28318530718;
    var sum = vec3<f32>(0.0);
    for (var i = 0u; i < taps; i++) {
        let t = (f32(i) + 0.5) / f32(taps);
        let a = angle + f32(i) * 2.39996;
        let offset = vec2<f32>(cos(a), sin(a) * aspect) * sqrt(t) * blur;
        var tap_uv = uv + offset;
        if !refraction_lands_behind(tap_uv, view_depth) {
            tap_uv = uv;
        }
        var tap = textureSampleLevel(t_transmission, s_environment, tap_uv, lod).rgb;
        let length_rgb = length(tap);
        if length_rgb > 0.0 {
            tap = min(tap, tap / length_rgb / clamp(blur * 0.5, 1e-3, 1.0));
        }
        sum += tap;
    }
    return sum / f32(taps);
}

@fragment
fn fs_depth_mask(from_vertex: Carried) {
    let in = received(from_vertex);
    depth_coverage(in);
}

fn mask_threshold(in: VertOut, maps: u32) -> f32 {
    let size = vec2<f32>(textureDimensions(t_diffuse));
    let dx = texture_gradient(dpdx(in.uv)) * size;
    let dy = texture_gradient(dpdy(in.uv)) * size;
    let noise = screen_noise(in.clip_pos.yx, u32(camera.projection.w));
    return cutout_threshold(maps, max(length(dx), length(dy)), in.uv, noise);
}

fn depth_coverage(in: VertOut) {
    let maps = surface_maps(in.part_meta.x);
    if ((maps >> 6u) & 3u) == 2u {
        var alpha = in.base_color.a;
        if has_colour_texture(in.part_meta.x) {
            alpha *= sample_mesh_texture(in.uv).a;
        }
        if alpha < mask_threshold(in, maps) { discard; }
    }
}

@fragment
fn fs_depth_fade(from_vertex: Carried) {
    let in = received(from_vertex);
    if lod_fade_noise(in.clip_pos) >= mesh.lod_fade { discard; }
    depth_coverage(in);
}

@fragment
fn fs_depth_fade_out(from_vertex: Carried) {
    let in = received(from_vertex);
    if lod_fade_noise(in.clip_pos) < mesh.lod_fade { discard; }
    depth_coverage(in);
}

@fragment
fn fs_main(from_vertex: Carried) -> FragmentOut {
    let in = received(from_vertex);
    return shade_fragment(in);
}

@fragment
fn fs_planar(from_vertex: Carried) -> FragmentOut {
    let in = received(from_vertex);
    if dot(camera.clip_plane.xyz, in.world_pos) + camera.clip_plane.w < 0.0 {
        discard;
    }
    return shade_fragment(in);
}

@fragment
fn fs_particle_motion(from_vertex: Carried) -> @location(0) vec4<f32> {
    let in = received(from_vertex);
    let coverage = in.base_color.a * sample_mesh_texture(in.uv).a;
    return vec4<f32>(motion_vector(in), 0.0, clamp(coverage * 1.5, 0.0, 1.0));
}

@fragment
fn fs_probe_bake(from_vertex: Carried) -> FragmentOut {
    let in = received(from_vertex);
    if dot(in.world_normal, camera.camera_pos.xyz - in.world_pos) < 0.0 {
        var inside: FragmentOut;
        inside.color = vec4<f32>(0.0, 0.0, 0.0, -1.0);
        return inside;
    }
    return shade_fragment(in);
}

fn lod_fade_noise(clip_pos: vec4<f32>) -> f32 {
    return screen_noise(clip_pos.xy, u32(camera.projection.w));
}

@fragment
fn fs_fade(from_vertex: Carried) -> FragmentOut {
    let in = received(from_vertex);
    if lod_fade_noise(in.clip_pos) >= mesh.lod_fade {
        discard;
    }
    return shade_fragment(in);
}

@fragment
fn fs_fade_out(from_vertex: Carried) -> FragmentOut {
    let in = received(from_vertex);
    if lod_fade_noise(in.clip_pos) < mesh.lod_fade {
        discard;
    }
    return shade_with_offset(in, mesh.lod_shadow_offset);
}


struct OitOut {
    @location(0) accumulated: vec4<f32>,
    @location(1) revealage: vec4<f32>,
}

fn oit_out(in: VertOut, premultiplied_color: vec3<f32>, coverage: f32) -> OitOut {
    let depth = max(in.view_depth, 0.0);
    let weight = clamp(
        10.0 / (1e-5 + pow(depth / 5.0, 2.0) + pow(depth / 200.0, 6.0)),
        1e-2,
        3e3,
    );
    var out: OitOut;
    out.accumulated = vec4<f32>(premultiplied_color, coverage) * weight;
    out.revealage = vec4<f32>(coverage);
    return out;
}

@fragment
fn fs_oit(from_vertex: Carried) -> OitOut {
    let in = received(from_vertex);
    let shaded = shade_fragment(in);
    let coverage = clamp(shaded.color.a, 0.0, 1.0);
    return oit_out(in, shaded.color.rgb * coverage, coverage);
}

@fragment
fn fs_oit_premultiplied(from_vertex: Carried) -> OitOut {
    let in = received(from_vertex);
    let shaded = shade_fragment(in);
    let coverage = clamp(shaded.color.a, 0.0, 1.0);
    return oit_out(in, shaded.color.rgb, coverage);
}

fn shade_fragment(in: VertOut) -> FragmentOut {
    return shade_with_offset(in, 0.0);
}

fn shade_with_offset(in: VertOut, shadow_offset: f32) -> FragmentOut {
    surface_fade = in.part_params.w;
    var n = normalize(in.world_normal);
    if in.part_meta.y == 6u {
        var shell: FragmentOut;
        shell.color = in.base_color;
        shell.motion = motion_out(in);
        return shell;
    }
    var albedo = in.base_color;
    let material = material_entry(in.part_meta.z);
    let material_id = material_draws_as(material, in.part_meta.z);
    let maps = surface_maps(in.part_meta.x);
    let has_surface_appearance = world_has(OFF_SURFACE_MAPS) && (maps & SURFACE_APPEARANCE) != 0u;
    let has_pack_material = world_has(OFF_PACK_MATERIALS) && material.model == MATERIAL_MODEL_PACK;
    var surface = material_plain();
    if has_surface_appearance {
        if !has_pack_material {
            surface.emission = material.emission;
        }
    } else if !has_pack_material {
        surface = material_entry_surface(material);
    }
    var emissive_mask = vec3<f32>(1.0);
    var normal_variance = 0.0;
    if has_surface_appearance {
        let uv_dx = dpdx(in.uv);
        let uv_dy = dpdy(in.uv);
        let dx = texture_gradient(uv_dx);
        let dy = texture_gradient(uv_dy);
        if has_colour_texture(in.part_meta.x) {
            let texel = textureSampleGrad(t_diffuse, s_diffuse, in.uv, dx, dy);
            let mode = (maps >> 6u) & 3u;
            albedo = vec4<f32>(albedo.rgb * texel.rgb, albedo.a * select(texel.a, 1.0, mode == 1u));
        }
        if world_has(OFF_ALPHA_MASK) && ((maps >> 6u) & 3u) == 2u {
            if albedo.a < mask_threshold(in, maps) { discard; }
            albedo.a = 1.0;
        }
        let emission = surface.emission;
        surface = material_plain();
        surface.emission = emission;
        surface.roughness = 0.5;
        surface.specular = 0.0;
        let needs_packed = (maps & (SURFACE_ROUGHNESS | SURFACE_METALNESS | SURFACE_OCCLUSION | SURFACE_EMISSIVE)) != 0u;
        var packed = vec4<f32>(1.0, 0.5, 0.0, 1.0);
        if needs_packed {
            packed = textureSampleGrad(t_surface_maps, s_diffuse, in.uv, dx, dy);
            if (maps & SURFACE_ROUGHNESS) != 0u {
                surface.roughness = clamp(packed.g, 0.03, 1.0);
            }
            if (maps & SURFACE_METALNESS) != 0u {
                surface.metallic = packed.b;
            }
            if (maps & SURFACE_OCCLUSION) != 0u {
                surface.occlusion = packed.r;
            }
        }
        if (maps & SURFACE_EMISSIVE_COLOR) != 0u {
            emissive_mask = textureSampleGrad(t_surface_emission, s_diffuse, in.uv, dx, dy).rgb;
        } else if (maps & SURFACE_EMISSIVE) != 0u {
            emissive_mask = vec3<f32>(packed.a);
        } else if (maps & SURFACE_EMISSIVE_MISSING) != 0u {
            emissive_mask = vec3<f32>(0.0);
        }
        if (maps & SURFACE_NORMAL) != 0u {
            var encoded = textureSampleGrad(t_surface_normal, s_diffuse, in.uv, dx, dy).rgb * 2.0 - vec3<f32>(1.0);
            if (maps & SURFACE_NORMAL_RG) != 0u {
                let xy = encoded.xy;
                encoded = vec3<f32>(xy, sqrt(max(1.0 - dot(xy, xy), 0.0)));
            }
            let frame = tangent_frame(n, in.world_pos, uv_dx, uv_dy);
            n = normalize(frame * normalize(encoded));
            normal_variance = normal_map_variance(length(encoded));
        }
    } else if has_colour_texture(in.part_meta.x) && in.part_meta.y != 2u {
        surface = material_plain();
        if in.part_meta.y == IMPOSTOR_STYLE {
            surface.roughness = 0.9;
            surface.specular = 0.0;
        } else {
            albedo *= sample_mesh_texture(in.uv);
        }
    } else if has_colour_texture(in.part_meta.x) && in.part_meta.y == 2u && n.y > 0.92 {
        albedo = sample_mesh_texture(in.uv);
        surface = material_plain();
    } else if !has_colour_texture(in.part_meta.x) {
        if has_pack_material {
            let object_normal = normalize(in.object_normal);
            let sample = sample_pack_material(
                material,
                in.object_pos,
                object_normal,
                max(in.view_depth, 0.0),
                in.world_pos,
                normalize(in.world_normal),
                normalize(camera.camera_pos.xyz - in.world_pos),
            );
            let influence = material.color_influence;
            var part_color = albedo.rgb;
            if material.picture_mean.w > 0.0 {
                let reference = mix(vec3<f32>(material.picture_mean.w), material.picture_mean.rgb, influence);
                part_color /= max(reference, vec3<f32>(0.02));
            }
            let tint = mix(vec3<f32>(1.0), part_color, influence);
            albedo = vec4<f32>(min(sample.albedo * tint, vec3<f32>(1.0)), albedo.a);
            surface.roughness = sample.roughness;
            surface.metallic = sample.metallic;
            surface.occlusion = sample.occlusion;
            surface.reflectance = material.reflectance;
            surface.emission = material.emission;
            surface.specular = 0.0;
            let gradients = source_material_uv_gradients(in.object_pos, object_normal) * sample.tiling;
            n = apply_tangent_normal(
                n,
                in.world_pos,
                gradients.xy,
                gradients.zw,
                sample.tangent_normal,
            );
        }
    }
    if material.overrides.x >= 0.0 {
        if (maps & SURFACE_ROUGHNESS) != 0u && ((maps >> 6u) & 3u) != 0u {
            surface.roughness = clamp(surface.roughness * material.overrides.x, 0.03, 1.0);
        } else { surface.roughness = clamp(material.overrides.x, 0.03, 1.0); }
    }
    if material.overrides.y >= 0.0 {
        if (maps & SURFACE_METALNESS) != 0u && ((maps >> 6u) & 3u) != 0u {
            surface.metallic = clamp(surface.metallic * material.overrides.y, 0.0, 1.0);
        } else { surface.metallic = clamp(material.overrides.y, 0.0, 1.0); }
    }
    albedo = vec4<f32>(albedo.rgb * material.tint.rgb, albedo.a);
    if world_has(OFF_SCRIPT_MATERIALS) && (material.flags & MATERIAL_FLAG_SCRIPT) != 0u {
        script_param_row = (material.flags >> 8u) & 0xffffu;
        let to_camera = camera.camera_pos.xyz - in.world_pos;
        let input = SurfaceInput(
            in.world_pos,
            n,
            in.object_pos,
            normalize(in.object_normal),
            in.uv,
            to_camera / max(length(to_camera), 1e-6),
            length(to_camera),
        );
        let base = SurfaceOutput(
            albedo,
            n,
            surface.roughness,
            surface.metallic,
            surface.emission,
            surface.occlusion,
        );
        let scripted = surface_script(material.flags >> 24u, input, base);
        albedo = clamp(scripted.color, vec4<f32>(0.0), vec4<f32>(64.0, 64.0, 64.0, 1.0));
        let normal_length = length(scripted.normal);
        n = select(n, scripted.normal / normal_length, normal_length > 1e-4);
        surface.roughness = clamp(scripted.roughness, 0.03, 1.0);
        surface.metallic = clamp(scripted.metallic, 0.0, 1.0);
        surface.emission = max(scripted.emission, 0.0);
        surface.occlusion = clamp(scripted.occlusion, 0.0, 1.0);
    }

    if in.part_meta.y == 4u || in.part_meta.y == 5u {
        var particle: FragmentOut;
        let coverage = albedo.a;
        if in.part_meta.y == 4u {
            particle.color = vec4<f32>(albedo.rgb * coverage, coverage);
        } else {
            particle.color = vec4<f32>(albedo.rgb * coverage, coverage);
        }
        particle.motion = motion_out(in);
        return particle;
    }
    if world_has(OFF_OUTLINES) && in.part_meta.y == 1u && camera.fog_params.w > 0.5 {
        let obj_normal = normalize(in.object_normal);
        let local_surface = surface_type(in.part_meta.w, face_id(obj_normal));
        if local_surface != 10u && surface_type(in.part_meta.w, adjacent_face(in.unit_pos, obj_normal)) != 10u {
            let edge = outline_edge(in.face_uv.xy, in.unit_pos, obj_normal);
            let outline = 1.0 - smoothstep(0.0, max(fwidth(edge) * 1.35, 0.001), edge);
            let outline_distance = 1.0 - smoothstep(150.0, 500.0, distance(camera.camera_pos.xyz, in.world_pos));
            albedo = vec4<f32>(albedo.rgb * mix(1.0, 0.62, outline * outline_distance), albedo.a);
        }
    }

    let plain_mode = u32(camera.local_meta.w);
    if world_has(OFF_DEBUG_VIEWS) && (plain_mode == 31u || plain_mode == 32u || plain_mode == 33u
        || plain_mode == 34u || plain_mode == 35u || plain_mode == 36u || plain_mode == 44u
        || plain_mode == 45u) {
        return plain_view(in, n, plain_mode);
    }
    return light_fragment(
        in,
        albedo,
        n,
        surface,
        material,
        material_id,
        emissive_mask,
        normal_variance,
        shadow_offset,
    );
}

fn plain_view(in: VertOut, n: vec3<f32>, mode: u32) -> FragmentOut {
    let toward = normalize(camera.camera_pos.xyz - in.world_pos);
    let facing = 0.35 + 0.65 * abs(dot(n, toward));
    var color = vec3<f32>(0.0);
    switch mode {
        case 31u: {
            let cells = floor(in.uv * 8.0);
            let odd = (i32(cells.x) + i32(cells.y)) & 1;
            let tile = fract(in.uv);
            let base = select(vec3<f32>(0.8), vec3<f32>(0.04), odd == 1);
            color = base * mix(vec3<f32>(1.0), vec3<f32>(0.6 + 0.4 * tile.x, 0.6 + 0.4 * tile.y, 0.75), 0.6) * facing;
        }
        case 32u: {
            var size = vec2<f32>(1024.0);
            if has_colour_texture(in.part_meta.x) {
                size = vec2<f32>(textureDimensions(t_diffuse));
            }
            let texels = 0.5 * (length(dpdx(in.uv) * size) + length(dpdy(in.uv) * size));
            let metres = 0.5 * (length(dpdx(in.world_pos)) + length(dpdy(in.world_pos)));
            let ratio = log2(max(texels / max(metres, 1e-6), 1e-3) / 512.0) * 0.5;
            let low = vec3<f32>(0.10, 0.30, 0.90);
            let mid = vec3<f32>(0.10, 0.75, 0.20);
            let high = vec3<f32>(0.85, 0.08, 0.08);
            color = select(mix(mid, high, clamp(ratio, 0.0, 1.0)), mix(mid, low, clamp(-ratio, 0.0, 1.0)), ratio < 0.0) * facing;
        }
        case 33u: {
            var h = in.part_meta.z * 747796405u + 2891336453u;
            h = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
            h = (h >> 22u) ^ h;
            let hue = f32(h & 1023u) / 1023.0;
            let k = fract(vec3<f32>(hue) + vec3<f32>(0.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0;
            color = clamp(abs(k - 3.0) - 1.0, vec3<f32>(0.0), vec3<f32>(1.0)) * 0.8 * facing + vec3<f32>(0.05);
        }
        case 34u: { color = in.base_color.rgb * facing; }
        case 35u: {
            let place = lightmap_place(in.face_uv.zw);
            if place.z < 0.0 {
                color = vec3<f32>(0.08, 0.12, 0.3) * facing;
            } else {
                let texel = floor(place.xy * vec2<f32>(textureDimensions(t_lightmaps).xy));
                let odd = (i32(texel.x) + i32(texel.y)) & 1;
                color = select(vec3<f32>(0.2, 0.75, 0.3), vec3<f32>(0.08, 0.35, 0.12), odd == 1) * facing;
            }
        }
        case 36u: {
            color = select(vec3<f32>(0.35, 0.35, 0.38), in.base_color.rgb, in.base_color.a < 0.0) * facing;
        }
        case 44u: { color = vec3<f32>(0.72) * facing; }
        default: {}
    }
    var out: FragmentOut;
    out.color = vec4<f32>(color, 1.0);
    out.motion = motion_out(in);
    return out;
}

@group(0) @binding(73) var t_screen_gi_light: texture_2d<f32>;
@group(0) @binding(74) var t_screen_gi_dir: texture_2d_array<f32>;

struct HalfResSamples {
    screen_light: vec4<f32>,
    gi_base: vec4<f32>,
    gi_dir: vec4<f32>,
    gi_slope_x: vec4<f32>,
    gi_slope_y: vec4<f32>,
    gi_flat: vec2<f32>,
}

fn blend_gi_layer(texels: array<vec2<i32>, 4>, weights: vec4<f32>, layer: i32) -> vec4<f32> {
    return textureLoad(t_screen_gi_dir, texels[0], layer, 0) * weights.x
        + textureLoad(t_screen_gi_dir, texels[1], layer, 0) * weights.y
        + textureLoad(t_screen_gi_dir, texels[2], layer, 0) * weights.z
        + textureLoad(t_screen_gi_dir, texels[3], layer, 0) * weights.w;
}

fn sample_half_res(
    pixel: vec2<i32>,
    view_depth: f32,
    want_screen: bool,
    want_gi: bool,
) -> HalfResSamples {
    var out = HalfResSamples(
        vec4<f32>(0.0, 0.0, 0.0, 1.0),
        vec4<f32>(0.0),
        vec4<f32>(0.5, 0.5, 0.5, 0.0),
        vec4<f32>(0.5),
        vec4<f32>(0.5),
        vec2<f32>(0.5),
    );
    let light_size = vec2<i32>(textureDimensions(t_screen_light));
    let depth_size = vec2<i32>(textureDimensions(t_screen_depth));
    if all(light_size == depth_size) {
        if want_screen {
            out.screen_light = textureLoad(t_screen_light, pixel, 0);
        }
        if want_gi {
            out.gi_dir = textureLoad(t_screen_gi_dir, pixel, 0, 0);
            if out.gi_dir.a > 0.0 {
                out.gi_base = textureLoad(t_screen_gi_light, pixel, 0);
                out.gi_slope_x = textureLoad(t_screen_gi_dir, pixel, 1, 0);
                out.gi_slope_y = textureLoad(t_screen_gi_dir, pixel, 2, 0);
                out.gi_flat = textureLoad(t_screen_gi_dir, pixel, 3, 0).xy;
            }
        }
        return out;
    }
    let coordinate = light_coordinate(pixel, depth_size);
    let uv = (coordinate + 0.5) / vec2<f32>(light_size);
    let base = vec2<i32>(floor(coordinate));
    let blend = fract(coordinate);
    let distance = max(view_depth, 1e-4);
    let tol = max(distance * 0.02, 0.02);
    let max_texel = light_size - 1;

    let t00 = clamp(base, vec2<i32>(0), max_texel);
    let t10 = clamp(base + vec2<i32>(1, 0), vec2<i32>(0), max_texel);
    let t01 = clamp(base + vec2<i32>(0, 1), vec2<i32>(0), max_texel);
    let t11 = clamp(base + vec2<i32>(1, 1), vec2<i32>(0), max_texel);

    let origin = light_grid_origin(depth_size);
    let z00 = textureLoad(t_screen_depth, 2 * t00 + origin, 0).r;
    let z10 = textureLoad(t_screen_depth, 2 * t10 + origin, 0).r;
    let z01 = textureLoad(t_screen_depth, 2 * t01 + origin, 0).r;
    let z11 = textureLoad(t_screen_depth, 2 * t11 + origin, 0).r;

    let z_denom = camera.projection.y / distance;
    let z_here = z_denom - camera.projection.x;
    let z_tol = (tol * 0.35 / distance) * z_denom;
    let max_dz = max(
        max(abs(z00 - z_here), abs(z10 - z_here)),
        max(abs(z01 - z_here), abs(z11 - z_here)),
    );
    if max_dz < z_tol {
        if want_screen {
            out.screen_light = textureSampleLevel(t_screen_light, s_environment, uv, 0.0);
        }
        if want_gi {
            out.gi_dir = textureSampleLevel(t_screen_gi_dir, s_environment, uv, 0, 0.0);
            if out.gi_dir.a > 0.0 {
                out.gi_base = textureSampleLevel(t_screen_gi_light, s_environment, uv, 0.0);
                out.gi_slope_x = textureSampleLevel(t_screen_gi_dir, s_environment, uv, 1, 0.0);
                out.gi_slope_y = textureSampleLevel(t_screen_gi_dir, s_environment, uv, 2, 0.0);
                out.gi_flat = textureSampleLevel(t_screen_gi_dir, s_environment, uv, 3, 0.0).xy;
            }
        }
        return out;
    }

    let d00 = abs(screen_linear_depth(z00) - distance);
    let d10 = abs(screen_linear_depth(z10) - distance);
    let d01 = abs(screen_linear_depth(z01) - distance);
    let d11 = abs(screen_linear_depth(z11) - distance);

    let inv_tol = 1.0 / tol;
    let w = vec4<f32>(
        (1.0 - blend.x) * (1.0 - blend.y) * max(0.0, 1.0 - d00 * inv_tol),
        blend.x * (1.0 - blend.y) * max(0.0, 1.0 - d10 * inv_tol),
        (1.0 - blend.x) * blend.y * max(0.0, 1.0 - d01 * inv_tol),
        blend.x * blend.y * max(0.0, 1.0 - d11 * inv_tol),
    );
    let w_sum = w.x + w.y + w.z + w.w;
    if w_sum > 1e-6 {
        let wn = w / w_sum;
        if want_screen {
            out.screen_light = textureLoad(t_screen_light, t00, 0) * wn.x
                + textureLoad(t_screen_light, t10, 0) * wn.y
                + textureLoad(t_screen_light, t01, 0) * wn.z
                + textureLoad(t_screen_light, t11, 0) * wn.w;
        }
        if want_gi {
            let texels = array<vec2<i32>, 4>(t00, t10, t01, t11);
            out.gi_dir = blend_gi_layer(texels, wn, 0);
            if out.gi_dir.a > 0.0 {
                out.gi_base = textureLoad(t_screen_gi_light, t00, 0) * wn.x
                    + textureLoad(t_screen_gi_light, t10, 0) * wn.y
                    + textureLoad(t_screen_gi_light, t01, 0) * wn.z
                    + textureLoad(t_screen_gi_light, t11, 0) * wn.w;
                out.gi_slope_x = blend_gi_layer(texels, wn, 1);
                out.gi_slope_y = blend_gi_layer(texels, wn, 2);
                out.gi_flat = blend_gi_layer(texels, wn, 3).xy;
            }
        }
        return out;
    }
    var closest = t00;
    var closest_d = d00;
    if d10 < closest_d { closest = t10; closest_d = d10; }
    if d01 < closest_d { closest = t01; closest_d = d01; }
    if d11 < closest_d { closest = t11; }
    if want_screen {
        out.screen_light = textureLoad(t_screen_light, closest, 0);
    }
    if want_gi {
        out.gi_base = textureLoad(t_screen_gi_light, closest, 0);
        out.gi_dir = textureLoad(t_screen_gi_dir, closest, 0, 0);
        out.gi_slope_x = textureLoad(t_screen_gi_dir, closest, 1, 0);
        out.gi_slope_y = textureLoad(t_screen_gi_dir, closest, 2, 0);
        out.gi_flat = textureLoad(t_screen_gi_dir, closest, 3, 0).xy;
    }
    return out;
}

@group(0) @binding(70) var t_screen_probe_light: texture_2d<f32>;
@group(0) @binding(71) var t_screen_probe_geo: texture_2d<f32>;
// Must match `SCREEN_PROBE_TILE` in `render/post/screen_probes.rs`.
const SCREEN_PROBE_TILE: f32 = 16.0;

fn screen_probe_normal(code: f32) -> vec3<f32> {
    let v = u32(code) - 1u;
    let e = vec2<f32>(f32(v / 1024u), f32(v % 1024u)) / 1023.0 * 2.0 - 1.0;
    var n = vec3<f32>(e.x, e.y, 1.0 - abs(e.x) - abs(e.y));
    let t = max(-n.z, 0.0);
    n.x += select(t, -t, n.x >= 0.0);
    n.y += select(t, -t, n.y >= 0.0);
    return normalize(n);
}

struct ScreenProbeLight {
    light: vec4<f32>,
    weight: f32,
}

fn screen_probe_light(position: vec3<f32>, n: vec3<f32>, previous_clip: vec4<f32>) -> ScreenProbeLight {
    var none = ScreenProbeLight(vec4<f32>(0.0), 0.0);
    if !screen_has(SCREEN_PROBES) || previous_clip.w <= 0.0 {
        return none;
    }
    let ndc = previous_clip.xy / previous_clip.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if any(uv <= vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0)) {
        return none;
    }
    let probes = vec2<i32>(textureDimensions(t_screen_probe_light));
    let g = uv * vec2<f32>(textureDimensions(t_screen_depth)) / SCREEN_PROBE_TILE - vec2<f32>(0.5);
    let base = vec2<i32>(floor(g));
    let f = g - floor(g);
    let reach = 0.02 * distance(position, camera.camera_pos.xyz) + 0.05;
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    var bilinear_total = 0.0;
    for (var corner = 0; corner < 4; corner += 1) {
        let offset = vec2<i32>(corner & 1, corner >> 1);
        let tile = clamp(base + offset, vec2<i32>(0), probes - vec2<i32>(1));
        let geo = textureLoad(t_screen_probe_geo, tile, 0);
        let bilinear = mix(1.0 - f.x, f.x, f32(offset.x)) * mix(1.0 - f.y, f.y, f32(offset.y));
        bilinear_total += bilinear;
        if geo.w < 1.0 {
            continue;
        }
        let probe_normal = screen_probe_normal(geo.w);
        let facing = pow(max(dot(probe_normal, n), 0.0), 8.0);
        let plane = abs(dot(position - geo.xyz, probe_normal));
        let w = bilinear * facing * (1.0 - smoothstep(0.0, reach, plane));
        sum += textureLoad(t_screen_probe_light, tile, 0) * w;
        total += w;
    }
    if total < 1e-4 {
        return none;
    }
    return ScreenProbeLight(sum / total, clamp(total / max(bilinear_total, 1e-4) * 2.0, 0.0, 1.0));
}

fn rain_exposure(position: vec3<f32>, geometric_normal: vec3<f32>) -> f32 {
    let grid = smoothstep(0.3, 0.65, legacy_light_grid_sample(position + vec3<f32>(0.0, 0.6, 0.0)).a);
    let upright = 1.0 - clamp(geometric_normal.y, 0.0, 1.0);
    let asked = position + geometric_normal * mix(0.05, 0.3, upright);
    let open = gi_rain_open(asked);
    return mix(grid, open.x, open.y);
}

const RIPPLE_CELL: f32 = 0.3;
const RIPPLE_LIFE: f32 = 0.8;
const RIPPLE_WAVES: f32 = 28.0;

fn rain_ripple_slope(position: vec2<f32>, seconds: f32, rain: f32) -> vec2<f32> {
    var slope = vec2<f32>(0.0);
    for (var layer = 0u; layer < 2u; layer += 1u) {
        let shift = vec2<f32>(0.37, 0.61) * f32(layer);
        let uv = position / RIPPLE_CELL + shift;
        let cell = floor(uv);
        let seed = cell + vec2<f32>(31.7, 7.3) * f32(layer);
        if hash21(seed + vec2<f32>(5.1, 1.7)) > rain {
            continue;
        }
        let centre = vec2<f32>(0.25) + 0.5 * vec2<f32>(hash21(seed), hash21(seed + vec2<f32>(3.3, 9.1)));
        let age = fract(seconds / RIPPLE_LIFE + hash21(seed + vec2<f32>(8.7, 2.9)));
        let offset = uv - cell - centre;
        let d = length(offset);
        let x = (d - age * 0.42) * RIPPLE_WAVES;
        let envelope = exp(-x * x * 0.125);
        let rise = (cos(x) - 0.25 * x * sin(x)) * envelope;
        let fade = (1.0 - age) * (1.0 - age);
        slope += offset / max(d, 1e-3) * rise * fade;
    }
    return slope * 1.0;
}

fn material_absorbs(id: u32) -> f32 {
    switch id {
        case MATERIAL_GRASS, MATERIAL_SAND, MATERIAL_GRAVEL, MATERIAL_MOSS, MATERIAL_FOLIAGE,
            MATERIAL_HAY, MATERIAL_THATCH, MATERIAL_FABRIC, MATERIAL_DENIM, MATERIAL_WOOL,
            MATERIAL_CARPET: { return 1.0; }
        case MATERIAL_GROUND: { return 0.5; }
        default: { return 0.0; }
    }
}

fn material_frozen(id: u32) -> bool {
    return id == MATERIAL_SNOW || id == MATERIAL_ICE;
}

fn soak(
    surface: DecalSurface,
    geometric_normal: vec3<f32>,
    wet: f32,
    film: f32,
    pooled: f32,
    material_id: u32,
) -> DecalSurface {
    var out = surface;
    let porosity = clamp((surface.roughness - 0.3) / 0.5, 0.0, 1.0) * (1.0 - surface.metallic);
    let darkening = mix(0.85, 0.42, porosity);
    out.albedo = surface.albedo * mix(1.0, darkening, wet) * mix(1.0, 0.65, pooled);
    let smooth_film = mix(
        mix(0.08, surface.roughness * 0.55, porosity * 0.5),
        surface.roughness * 0.8,
        material_absorbs(material_id),
    );
    out.roughness = mix(mix(surface.roughness, min(surface.roughness, smooth_film), film), 0.035, pooled);
    out.normal = normalize(mix(surface.normal, geometric_normal, clamp(film * 0.35 + pooled, 0.0, 1.0)));
    return out;
}

fn apply_waterside(
    position: vec3<f32>,
    geometric_normal: vec3<f32>,
    surface: DecalSurface,
    material_id: u32,
) -> DecalSurface {
    if material_frozen(material_id) {
        return surface;
    }
    let wet = waterside(position);
    if wet.x <= 0.0 {
        return surface;
    }
    return soak(surface, geometric_normal, wet.x, wet.y, 0.0, material_id);
}

fn apply_wetness(
    position: vec3<f32>,
    geometric_normal: vec3<f32>,
    surface: DecalSurface,
    material_id: u32,
) -> DecalSurface {
    var wet_surface = surface;
    let footprint = length(dpdx(position.xz)) + length(dpdy(position.xz));
    if material_frozen(material_id) {
        return wet_surface;
    }
    let wetness = camera.weather.x;
    let puddles = camera.weather.y;
    let up = geometric_normal.y;
    let facing = mix(0.6, 1.0, clamp(up, 0.0, 1.0)) * smoothstep(-0.25, 0.0, up);
    if facing <= 0.0 {
        return wet_surface;
    }
    let exposure = rain_exposure(position, geometric_normal);
    if exposure <= 0.0 {
        return wet_surface;
    }
    var pooled = 0.0;
    let pooling = puddles * (1.0 - material_absorbs(material_id));
    if pooling > 0.0 {
        let flat = smoothstep(0.9, 0.98, up);
        let field = fbm(position.xz * 0.35 + vec2<f32>(13.7, 41.3));
        let level = mix(0.82, 0.32, pooling);
        pooled = smoothstep(level, level + 0.06, field) * flat * exposure;
    }
    let wet = max(clamp(wetness * exposure * facing, 0.0, 1.0), pooled);
    if wet <= 0.0 {
        return wet_surface;
    }
    wet_surface = soak(surface, geometric_normal, wet, wet, pooled, material_id);
    let rain = camera.weather.z * exposure;
    let ripples = (pooled + 0.25 * wet * smoothstep(0.9, 0.98, up)) * (1.0 - smoothstep(0.008, 0.03, footprint));
    if rain > 0.0 && ripples > 0.0 {
        let slope = rain_ripple_slope(position.xz, camera.weather.w, rain) * ripples;
        wet_surface.normal = normalize(wet_surface.normal - vec3<f32>(slope.x, 0.0, slope.y));
    }
    return wet_surface;
}

fn apply_snow(position: vec3<f32>, geometric_normal: vec3<f32>, surface: DecalSurface) -> DecalSurface {
    var snowed = surface;
    let coverage = camera.effects.x;
    let facing = mix(geometric_normal.y, surface.normal.y, 0.5);
    let drift = fbm(position.xz * 1.3 + vec2<f32>(3.1, 7.7)) - 0.5;
    let threshold = 1.0 - coverage * 1.15 + drift * 0.35 * (1.0 - 0.5 * coverage);
    var amount = smoothstep(threshold, threshold + 0.12, facing);
    if amount <= 0.0 {
        return snowed;
    }
    amount *= rain_exposure(position, geometric_normal);
    if amount <= 0.0 {
        return snowed;
    }
    snowed.albedo = mix(surface.albedo, vec3<f32>(0.86, 0.88, 0.92), amount);
    snowed.roughness = mix(surface.roughness, 0.75, amount);
    snowed.metallic = mix(surface.metallic, 0.0, amount);
    snowed.occlusion = mix(surface.occlusion, 1.0, amount * 0.5);
    snowed.normal = normalize(mix(surface.normal, geometric_normal, amount * 0.8));
    return snowed;
}

fn receiver_normal(position: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    let face = cross(dpdx(position), dpdy(position));
    let area_squared = dot(face, face);
    if area_squared < 1e-24 {
        return normal;
    }
    return face * select(-1.0, 1.0, dot(face, normal) >= 0.0) * inverseSqrt(area_squared);
}

fn mesh_sphere(position: vec3<f32>, blended: vec3<f32>, face: vec3<f32>) -> MeshSphere {
    let across = dpdx(position);
    let down = dpdy(position);
    let turn_across = dpdx(blended);
    let turn_down = dpdy(blended);
    let area = cross(across, down);
    let area_squared = dot(area, area);
    if area_squared < 1e-24 {
        return NOT_ROUND;
    }
    let u = cross(down, area) / area_squared;
    let v = cross(area, across) / area_squared;
    let spread = dot(turn_across, u) + dot(turn_down, v);
    let turn = dot(turn_across, turn_across) * dot(u, u)
        + dot(turn_down, turn_down) * dot(v, v)
        + 2.0 * dot(turn_across, turn_down) * dot(u, v);
    let short = clamp(1.0 - dot(blended, blended), 0.0, 1.0);
    let bend = length(cross(face, normalize(blended)));
    let curvature = max(spread, 0.0);
    let residual = 1.0 - curvature * curvature / max(2.0 * turn, 1e-6);
    let fold = min(8.0 * max(bend, sqrt(max(short - 1e-6, 0.0))), 0.5)
        * (1.0 - smoothstep(0.5, 0.7, bend))
        * smoothstep(0.0001, 0.01, residual);
    let share = 1.0 - smoothstep(0.85, 0.95, bend);
    let radius = select(0.0, sqrt(2.0 / max(turn, 1e-6)) * share, spread > 0.0);
    let relief = min(FOLD_HEIGHT, FOLD_SHARE * inverseSqrt(max(turn, 1e-6)));
    return MeshSphere(radius, short, fold, relief);
}

fn light_fragment(
    in: VertOut,
    albedo_in: vec4<f32>,
    n_in: vec3<f32>,
    surface_in: MaterialSurface,
    material: MaterialEntry,
    material_id: u32,
    emissive_mask: vec3<f32>,
    normal_variance: f32,
    shadow_offset: f32,
) -> FragmentOut {
    var albedo = albedo_in;
    var n = n_in;
    var surface = surface_in;
    let geometric_normal = normalize(in.world_normal);
    if mesh.render_layer != 1u {
        let painted = apply_decals(
            in.world_pos,
            dpdx(in.world_pos),
            dpdy(in.world_pos),
            geometric_normal,
            DecalSurface(albedo.rgb, n, surface.roughness, surface.metallic, surface.occlusion),
        );
        albedo = vec4<f32>(painted.albedo, albedo.a);
        n = painted.normal;
        surface.roughness = painted.roughness;
        surface.metallic = painted.metallic;
        surface.occlusion = painted.occlusion;
    }
    if world_has(OFF_WATERSIDE) && mesh.render_layer != 1u {
        let soaked = apply_waterside(
            in.world_pos,
            geometric_normal,
            DecalSurface(albedo.rgb, n, surface.roughness, surface.metallic, surface.occlusion),
            material_id,
        );
        albedo = vec4<f32>(soaked.albedo, albedo.a);
        n = soaked.normal;
        surface.roughness = soaked.roughness;
    }
    if world_has(OFF_WEATHER) && (camera.weather.x > 0.0 || camera.weather.y > 0.0) && mesh.render_layer != 1u {
        let soaked = apply_wetness(
            in.world_pos,
            geometric_normal,
            DecalSurface(albedo.rgb, n, surface.roughness, surface.metallic, surface.occlusion),
            material_id,
        );
        albedo = vec4<f32>(soaked.albedo, albedo.a);
        n = soaked.normal;
        surface.roughness = soaked.roughness;
    }
    if world_has(OFF_WEATHER) && camera.effects.x > 0.0 && mesh.render_layer != 1u {
        let covered = apply_snow(
            in.world_pos,
            geometric_normal,
            DecalSurface(albedo.rgb, n, surface.roughness, surface.metallic, surface.occlusion),
        );
        albedo = vec4<f32>(covered.albedo, albedo.a);
        n = covered.normal;
        surface.roughness = covered.roughness;
        surface.metallic = covered.metallic;
        surface.occlusion = covered.occlusion;
    }

    let sun = normalize(camera.sun_dir.xyz);
    let realistic_lighting = realistic_lighting_on();
    let receiver = receiver_normal(in.world_pos, geometric_normal);
    let sphere = mesh_sphere(in.world_pos, in.world_normal, receiver);
    let shadow_position = in.world_pos + receiver * shadow_offset;
    let view = normalize(camera.camera_pos.xyz - in.world_pos);
    let n_dot_v = clamp(dot(n, view), 1e-4, 1.0);

    let variant_row = (material.flags & MATERIAL_FLAG_VARIANT) != 0u;
    let set_transmission = select(
        0.0,
        material.specular.w * (1.0 - in.base_color.a),
        screen_has(FRAME_TRANSMISSION),
    );
    let transmission = select(
        0.0,
        select(set_transmission, material.specular.w, variant_row),
        world_has(OFF_TRANSMISSION) && realistic_lighting_on(),
    );

    let part_reflectance = select(
        0.0,
        clamp(in.part_params.z, 0.0, 1.0) * 0.8,
        material_id == MATERIAL_PLASTIC || material_id == MATERIAL_GLOSSY_PLASTIC,
    );
    let reflectance = clamp(max(part_reflectance, surface.reflectance), 0.0, 1.0)
        * (1.0 - transmission);
    let mirror = select(0.0, part_reflectance / 0.8, realistic_lighting);
    let roughness = specular_antialiased(
        clamp(mix(surface.roughness, 0.03, mirror * mirror), 0.03, 1.0),
        n,
        normal_variance,
    );
    let ior_ratio = (material.relief.x - 1.0) / (material.relief.x + 1.0);
    let dielectric_f0 = mix(
        clamp(0.02 + 0.06 * surface.specular, 0.0, 0.16),
        ior_ratio * ior_ratio,
        transmission,
    );
    let tinted_f0 = mix(vec3<f32>(dielectric_f0), vec3<f32>(1.0), reflectance) * material.specular.rgb;
    let f0 = mix(tinted_f0, albedo.rgb, surface.metallic);

    var layers = surface_layers_none(geometric_normal);
    if world_has(OFF_SURFACE_LAYERS) {
        layers.clearcoat = material.coat.x;
        layers.clearcoat_roughness = clamp(material.coat.y, 0.03, 1.0);
        layers.anisotropy = material.coat.z;
        if layers.anisotropy > 0.0 {
            let up = normalize(in.object_up);
            let around = cross(up, n);
            var grain_frame: mat3x3<f32>;
            if dot(around, around) > 0.01 {
                let t = normalize(around);
                grain_frame = mat3x3<f32>(t, cross(n, t), n);
            } else {
                let grain_gradients = select(
                    source_material_uv_gradients(in.object_pos, normalize(in.object_normal)),
                    vec4<f32>(dpdx(in.uv), dpdy(in.uv)),
                    has_colour_texture(in.part_meta.x) || (surface_maps(in.part_meta.x) & SURFACE_APPEARANCE) != 0u,
                );
                grain_frame = tangent_frame(n, in.world_pos, grain_gradients.xy, grain_gradients.zw);
            }
            let turned = grain_frame[0] * cos(material.coat.w) + grain_frame[1] * sin(material.coat.w);
            let tangent = normalize(turned - n * dot(n, turned));
            layers.tangent = tangent;
            layers.bitangent = cross(n, tangent);
        }
        layers.sheen = material.sheen.rgb * mix(vec3<f32>(1.0), albedo.rgb, material.overrides.w);
        layers.sheen_roughness = material.sheen.w;
        layers.subsurface = material.subsurface.w;
        layers.subsurface_color = material.subsurface.rgb;
        if layers.subsurface > 0.0 {
            layers.curvature = clamp(
                length(fwidth(geometric_normal)) / max(length(fwidth(in.world_pos)), 1e-5),
                0.0,
                200.0,
            );
        }
    }
    if realistic_lighting {
        layers.diffuse_roughness = max(material.relief.w, 0.0);
        layers.diffuse_albedo = albedo.rgb;
    }

    let local_lights = accumulate_local_lights(
        in.world_pos,
        in.current_clip,
        n,
        geometric_normal,
        receiver,
        sphere,
        shadow_position,
        view,
        f0,
        roughness,
        in.clip_pos.xy,
        select(1u, 2u, mesh.render_layer == 1u),
        mesh.render_layer != 1u,
        layers,
    );

    var light_volume = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    if realistic_lighting {
        light_volume.a = legacy_light_grid_sky(in.world_pos + geometric_normal * 1.68);
    } else {
        light_volume = legacy_light_grid_sample(in.world_pos + geometric_normal * 1.68);
    }
    let sun_active = max3(camera.key_color.rgb) > 0.0;
    let debug_active = world_has(OFF_DEBUG_VIEWS) && u32(camera.local_meta.w) != 0u;
    let sun_lit = (sun_active && (dot(n, sun) > 0.0
        || (world_has(OFF_SURFACE_LAYERS) && (layers.subsurface > 0.0
            || (layers.clearcoat > 0.0 && dot(layers.coat_normal, sun) > 0.0)))))
        || debug_active;
    var cascade_visibility = 0.0;
    if sun_lit {
        cascade_visibility = sun_shadow(shadow_position, receiver, geometric_normal, sphere, in.clip_pos.xy)
            * cloud_shadow(in.world_pos);
        if realistic_lighting && mesh.render_layer != 1u && camera.ambient.a > 0.5
            && cascade_visibility > 0.0 && dot(receiver, sun) > 0.0 {
            cascade_visibility *= contact_shadow(shadow_position, receiver, sun, camera.screen_space.y);
        }
    }
    let visibility = cascade_visibility * select(light_volume.a, 1.0, realistic_lighting);
    let sky_visibility = select(
        1.0,
        mix(1.0, light_volume.a, camera.light_grid_size.w),
        realistic_lighting,
    );

    let opaque_world = mesh.render_layer != 1u && in.base_color.a >= 0.999 && transmission <= 0.0;
    let wants_screen_occ = screen_has(SCREEN_OCCLUSION) && opaque_world;
    let use_screen_gi = realistic_lighting
        && world_has(OFF_DYNAMIC_GI)
        && world_has(OFF_SCREEN_GI)
        && (!world_has(OFF_INLINE_GI) || (screen_has(SCREEN_GI) && opaque_world));
    var screen_visibility = 1.0;
    var screen_bounce = vec3<f32>(0.0);
    var screen_gi_base = vec4<f32>(0.0);
    var screen_gi_dir = vec4<f32>(0.5, 0.5, 0.5, 0.0);
    if wants_screen_occ || use_screen_gi {
        let half = sample_half_res(
            vec2<i32>(in.clip_pos.xy),
            in.view_depth,
            wants_screen_occ,
            use_screen_gi,
        );
        if wants_screen_occ {
            screen_visibility = half.screen_light.a;
            if realistic_lighting && screen_has(SCREEN_INDIRECT) {
                screen_bounce = half.screen_light.rgb;
            }
        }
        screen_gi_dir = half.gi_dir;
        if use_screen_gi && screen_gi_dir.a > 0.0 {
            var turn = gi_facing(gi_facing_axes(), n) - (half.gi_flat - 0.5) * 2.0 * GI_FACING_RANGE;
            turn *= min(1.0, GI_SLOPE_REACH / max(length(turn), 1e-4)) * 2.0 * GI_SLOPE_RANGE;
            let slope = (half.gi_slope_x - 0.5) * turn.x + (half.gi_slope_y - 0.5) * turn.y;
            screen_gi_base = half.gi_base * max(1.0 + slope, vec4<f32>(0.15));
            screen_gi_base.a = min(screen_gi_base.a, 1.0);
        }
    }

    let under_sheen = 1.0 - sheen_albedo(layers, n_dot_v);

    var key = vec3<f32>(0.0);
    if sun_active {
        let caustic = caustic_gain(
            in.world_pos,
            camera.submerged_water.x - in.world_pos.y,
            camera.submerged_water.y * camera.submerged_water.w,
            camera.submerged_water.z,
            visibility,
            max(length(dpdx(in.world_pos.xz)), length(dpdy(in.world_pos.xz))),
        );
        key = diffuse_response(n, view, sun, layers) * visibility * caustic;
        if world_has(OFF_SURFACE_LAYERS) && realistic_lighting && layers.subsurface > 0.0 {
            key += sun_transmission(in.world_pos, geometric_normal, view, sun, layers)
                * cloud_shadow(in.world_pos) * caustic;
        }
    }
    let reflection_normal = anisotropic_reflection_normal(n, view, roughness, layers);
    let reflection_direction = reflect(-view, reflection_normal);
    let probes = reflection_probe_light(in.world_pos, n, reflection_direction, roughness);
    var indirect = vec3<f32>(0.0);
    var reflected_sky = sky_visibility * sky_visibility;
    var probe_scale = 1.0;
    var probe_volume = VolumeLight(vec3<f32>(0.0), 0.0, 0.0);
    var shown_volume_light = vec3<f32>(0.0);
    var reflected_fill = vec3<f32>(0.0);
    var gi_shown = vec4<f32>(0.0);
    var gi_cascade_shown = vec2<f32>(-1.0, 0.0);
    var gi_nearest_shown = vec3<f32>(0.0);
    var gi_diag_shown = vec3<f32>(0.0);
    var gi_dominant_light = vec3<f32>(0.0);
    var gi_dominant = vec4<f32>(0.0);
    var gi_sky_from = vec3<f32>(0.0);
    if realistic_lighting {
        let up_amount = 0.5 + 0.5 * n.y;
        let ground_bounce = 0.3;
        let hemisphere = camera.ambient.rgb * mix(ground_bounce, 1.0, up_amount);
        let sky_diffuse = mix(
            environment_diffuse(n) * sky_visibility,
            probes.diffuse,
            probes.diffuse_weight,
        );
        indirect = mix(camera.indoor_ambient.rgb, hemisphere, sky_visibility)
            + sky_diffuse * camera.lighting_params.z;
        let volume = probe_volume_light(in.world_pos, n, view);
        let debug_gi = world_has(OFF_DEBUG_VIEWS) && u32(camera.local_meta.w) != 0u;
        if use_screen_gi && !debug_gi {
            let gi_weight = screen_gi_dir.a;
            if gi_weight > 0.0 {
                let gi_base = screen_gi_base;
                let gi_r = screen_gi_dir.rgb * 2.0 - vec3<f32>(1.0);
                let screen_probes = screen_probe_light(in.world_pos, n, in.previous_clip);
                if volume.weight >= 0.999 {
                    let gi_sky = mix(gi_base.a, screen_probes.light.a, screen_probes.weight);
                    reflected_sky = mix(reflected_sky, sky_visibility * gi_sky, gi_weight);
                } else {
                    let diffuse_rgb = gi_base.rgb * max(1.0 + dot(gi_r, n), 0.15);
                    let gi_val = mix(vec4<f32>(diffuse_rgb, gi_base.a), screen_probes.light, screen_probes.weight);
                    let gi_sky = gi_val.a;
                    let gi_indirect = (gi_val.rgb
                        + camera.indoor_ambient.rgb * (1.0 - gi_sky)) * gi.tune.x;
                    indirect = mix(indirect, gi_indirect, gi_weight);
                    reflected_sky = mix(reflected_sky, sky_visibility * gi_sky, gi_weight);
                    if probes.specular_weight < 0.999 {
                        let second_rgb = gi_base.rgb * max(1.0 + dot(gi_r, reflection_direction), 0.15);
                        reflected_fill = second_rgb * (1.0 - gi_sky) * gi_weight * gi.tune.x;
                    }
                }
            }
        } else if world_has(OFF_INLINE_GI) {
            if volume.weight >= 0.999 && !debug_gi {
                let gi_sampled = gi_light_diffuse(in.world_pos, n, view);
                if gi_sampled.weight > 0.0 {
                    let screen_probes = screen_probe_light(in.world_pos, n, in.previous_clip);
                    let gi_sky = mix(gi_sampled.light.a, screen_probes.light.a, screen_probes.weight);
                    reflected_sky = mix(reflected_sky, sky_visibility * gi_sky, gi_sampled.weight);
                }
            } else if probes.specular_weight >= 0.999 && !debug_gi {
                var gi_sampled = gi_light_diffuse(in.world_pos, n, view);
                if gi_sampled.weight > 0.0 {
                    let screen_probes = screen_probe_light(in.world_pos, n, in.previous_clip);
                    gi_sampled.light = mix(gi_sampled.light, screen_probes.light, screen_probes.weight);
                    let gi_sky = gi_sampled.light.a;
                    let gi_indirect = (gi_sampled.light.rgb
                        + camera.indoor_ambient.rgb * (1.0 - gi_sky)) * gi.tune.x;
                    indirect = mix(indirect, gi_indirect, gi_sampled.weight);
                    reflected_sky = mix(reflected_sky, sky_visibility * gi_sky, gi_sampled.weight);
                }
            } else {
                var gi_sampled = gi_light(
                    in.world_pos,
                    n,
                    view,
                    reflection_direction,
                );
                if gi_sampled.weight > 0.0 {
                    let screen_probes = screen_probe_light(in.world_pos, n, in.previous_clip);
                    gi_sampled.light = mix(gi_sampled.light, screen_probes.light, screen_probes.weight);
                    let gi_sky = gi_sampled.light.a;
                    let gi_indirect = (gi_sampled.light.rgb
                        + camera.indoor_ambient.rgb * (1.0 - gi_sky)) * gi.tune.x;
                    indirect = mix(indirect, gi_indirect, gi_sampled.weight);
                    reflected_sky = mix(reflected_sky, sky_visibility * gi_sky, gi_sampled.weight);
                    reflected_fill = gi_sampled.second * (1.0 - gi_sky) * gi_sampled.weight * gi.tune.x;
                    if world_has(OFF_DEBUG_VIEWS) {
                        gi_shown = vec4<f32>(gi_indirect, gi_sky);
                        gi_cascade_shown = vec2<f32>(gi_sampled.cascade, gi_sampled.valid);
                        gi_nearest_shown = gi_sampled.nearest;
                        gi_diag_shown = gi_sampled.diag;
                        gi_dominant_light = gi_sampled.dominant_light;
                        gi_dominant = gi_sampled.dominant;
                        gi_sky_from = gi_sampled.sky_from;
                    }
                }
            }
        }
        if volume.weight > 0.0 {
            let open_sky = hemisphere + environment_diffuse(n) * camera.lighting_params.z;
            let volume_light = volume.irradiance + open_sky * volume.sky
                + camera.indoor_ambient.rgb * (1.0 - volume.sky);
            reflected_sky *= mix(1.0, volume.sky, volume.weight);
            probe_scale = reflection_normalization(probes, volume, volume_light);
            indirect = mix(indirect, volume_light, volume.weight);
            reflected_fill *= 1.0 - volume.weight;
            probe_volume = volume;
            shown_volume_light = volume_light;
        }
        let lightmap = lightmap_light(in.face_uv.zw);
        if lightmap.a >= 0.0 {
            let open_sky = hemisphere + environment_diffuse(n) * camera.lighting_params.z;
            indirect = lightmap.rgb + open_sky * lightmap.a
                + camera.indoor_ambient.rgb * (1.0 - lightmap.a);
            reflected_sky = min(reflected_sky, lightmap.a * lightmap.a);
            reflected_fill = vec3<f32>(0.0);
        }
    } else {
        let fill = max(dot(n, normalize(vec3<f32>(-sun.x, 0.35, -sun.z))), 0.0);
        var ambient = camera.ambient.rgb;
        let lightmap = lightmap_light(in.face_uv.zw);
        if lightmap.a >= 0.0 {
            ambient = lightmap.rgb + camera.ambient.rgb * lightmap.a
                + camera.indoor_ambient.rgb * (1.0 - lightmap.a);
        }
        indirect = ambient + light_volume.rgb
            + fill * camera.fill_color.rgb;
    }
    var direct = local_lights.diffuse;
    var direct_specular = local_lights.specular;
    var layered = local_lights.layered;
    if sun_active {
        let sun_coat = clearcoat_direct(layers, view, sun, sun_lobe_widening(layers.clearcoat_roughness).x);
        let sun_under = (1.0 - sun_coat.fresnel) * under_sheen;
        direct += key * camera.key_color.rgb * sun_under;
        if visibility > 0.0 {
            let sun_widening = sun_lobe_widening(roughness);
            direct_specular += base_specular(n, view, sun, f0, sun_widening.x, layers) * sun_widening.y
                * camera.key_color.rgb
                * visibility
                * sun_under;
            if world_has(OFF_SURFACE_LAYERS) {
                let coat_widening = sun_lobe_widening(layers.clearcoat_roughness);
                layered += (sun_coat.specular * coat_widening.y + sheen_direct(n, view, sun, layers))
                    * camera.key_color.rgb
                    * visibility;
            }
        }
    }
    let first_local_visibility = local_lights.first_visibility;

    let specular_visibility = select(
        1.0,
        clamp(
            pow(n_dot_v + screen_visibility, exp2(-16.0 * roughness * roughness - 1.0))
                - 1.0 + screen_visibility,
            0.0,
            1.0,
        ),
        screen_visibility < 0.999,
    );
    let environment_light = (probes.specular * probe_scale
        + (environment_reflection(reflection_direction, roughness) * reflected_sky + reflected_fill)
            * (1.0 - probes.specular_weight))
        * surface.occlusion
        * specular_visibility
        * select(1.0, camera.lighting_params.w, realistic_lighting);
    var coat_environment = vec3<f32>(0.0);
    var coat_albedo = vec3<f32>(0.0);
    var coat_fresnel = 0.0;
    if world_has(OFF_SURFACE_LAYERS) && layers.clearcoat > 0.0 {
        let coat_n_dot_v = clamp(dot(layers.coat_normal, view), 1e-4, 1.0);
        let coat_direction = reflect(-view, layers.coat_normal);
        let coat_probes = reflection_probe_light(
            in.world_pos,
            layers.coat_normal,
            coat_direction,
            layers.clearcoat_roughness,
        );
        let coat_light = (coat_probes.specular * probe_scale
            + environment_reflection(coat_direction, layers.clearcoat_roughness) * reflected_sky
                * (1.0 - coat_probes.specular_weight))
            * specular_visibility
            * select(1.0, camera.lighting_params.w, realistic_lighting);
        let coat_dfg = dfg(coat_n_dot_v, layers.clearcoat_roughness);
        coat_albedo = vec3<f32>((0.04 * coat_dfg.x + coat_dfg.y) * layers.clearcoat);
        coat_environment = coat_light * coat_albedo;
        coat_fresnel = clearcoat_fresnel(layers, coat_n_dot_v);
    }
    let environment_under = (1.0 - coat_fresnel) * under_sheen;
    var sheen_environment = vec3<f32>(0.0);
    if world_has(OFF_SURFACE_LAYERS) && max3(layers.sheen) > 0.0 {
        let sheen_share = sheen_albedo(layers, n_dot_v) / max(max3(layers.sheen), 1e-4);
        sheen_environment = layers.sheen * sheen_share * indirect * screen_visibility * surface.occlusion;
    }
    let trace_coat = world_has(OFF_SURFACE_LAYERS) && layers.clearcoat > 0.0;
    let traced_normal = select(n, layers.coat_normal, trace_coat);
    let traced_roughness = select(roughness, layers.clearcoat_roughness, trace_coat);

    var indirect_color: vec3<f32>;
    var color: vec3<f32>;
    var traced = realistic_lighting && screen_has(SCREEN_REFLECTIONS)
        && mesh.render_layer != 1u && in.base_color.a >= 0.999 && transmission <= 0.0
        && traced_roughness < 0.75;
    var set_aside = vec3<f32>(0.0);
    var specular_albedo = vec3<f32>(0.0);
    if realistic_lighting {
        let diffuse_color = albedo.rgb * (1.0 - surface.metallic) * (1.0 - transmission);
        let response = environment_response(
            f0,
            tinted_f0,
            diffuse_color,
            n_dot_v,
            roughness,
        );
        if traced && !trace_coat && surface.metallic < 0.05 && traced_roughness >= 0.62 && max3(response.specular) < 0.08 {
            traced = false;
        }
        let occlusion = select(
            occlusion_multibounce(screen_visibility, diffuse_color),
            vec3<f32>(screen_visibility),
            screen_has(SCREEN_INDIRECT),
        );
        let occluded = indirect * occlusion + screen_bounce;
        let reflected = response.specular * environment_light;
        let base_traced = traced && !trace_coat;
        indirect_color = (response.diffuse * eon_ambient(n_dot_v, layers) * occluded * surface.occlusion
            + select(reflected, vec3<f32>(0.0), base_traced)) * environment_under
            + select(coat_environment, vec3<f32>(0.0), traced && trace_coat)
            + sheen_environment;
        if traced {
            if trace_coat {
                set_aside = coat_environment;
                specular_albedo = coat_albedo;
            } else {
                set_aside = reflected * environment_under;
                specular_albedo = response.specular * environment_under;
            }
        }
        color = diffuse_color * response.diffuse_share * direct
            + direct_specular * response.energy_compensation
            + indirect_color
            + layered;
    } else {
        let diffuse_weight =
            (1.0 - reflectance) * (1.0 - dielectric_f0) * (1.0 - surface.metallic) * (1.0 - transmission);
        let diffuse_color = albedo.rgb * diffuse_weight;
        let environment_specular = environment_light * environment_brdf(f0, roughness, n_dot_v);
        let occluded = indirect * screen_visibility;
        indirect_color = (diffuse_color * occluded * surface.occlusion + environment_specular) * environment_under
            + coat_environment
            + sheen_environment;
        color = diffuse_color * (occluded * environment_under + direct) + direct_specular
            + environment_specular * environment_under + coat_environment + sheen_environment + layered;
    }
    color += albedo.rgb * surface.emission;
    color += material.emissive.rgb * emissive_mask;

    var coverage = albedo.a;
    if world_has(OFF_TRANSMISSION) && transmission > 0.0 {
        let transmission_dfg = dfg(n_dot_v, roughness);
        let through = (vec3<f32>(1.0) - (f0 * transmission_dfg.x + transmission_dfg.y)) * transmission;
        if screen_has(FRAME_TRANSMISSION) {
            if !variant_row {
                coverage = 1.0;
            }
            let behind = transmitted_light(
                in.world_pos,
                n,
                view,
                material.relief.x,
                material.emissive.w,
                roughness,
                in.clip_pos.xy,
                max(in.view_depth, 0.0),
            );
            color += without_air(behind, in.world_pos) * albedo.rgb * through;
        } else {
            let tinted = through * albedo.rgb;
            let passed = clamp(min(tinted.r, min(tinted.g, tinted.b)), 0.0, 0.98);
            color += (tinted - vec3<f32>(passed)) * environment_diffuse(-view) * sky_visibility;
            let kept = 1.0 - passed;
            color /= kept;
            coverage *= kept;
        }
    }

    let debug_mode = u32(camera.local_meta.w);
    if world_has(OFF_DEBUG_VIEWS) && debug_mode != 0u {
        var debug_color = vec3<f32>(0.0);
        switch debug_mode {
            case 1u: {
                let index = cascade_index(in.world_pos, normalize(in.world_normal));
                if index == 0u { debug_color = vec3<f32>(0.9, 0.2, 0.2); }
                else if index == 1u { debug_color = vec3<f32>(0.2, 0.9, 0.2); }
                else if index == 2u { debug_color = vec3<f32>(0.2, 0.4, 0.9); }
                else if index == 3u { debug_color = vec3<f32>(0.9, 0.8, 0.2); }
                else if index == 4u { debug_color = vec3<f32>(0.2, 0.9, 0.9); }
                else if index == FAR_CASCADE { debug_color = vec3<f32>(0.8, 0.3, 0.9); }
                else { debug_color = vec3<f32>(0.05); }
                debug_color *= mix(0.35, 1.0, cascade_visibility);
            }
            case 2u: { debug_color = vec3<f32>(cascade_visibility); }
            case 3u: { debug_color = n * 0.5 + vec3<f32>(0.5); }
            case 4u: { debug_color = albedo.rgb; }
            case 30u: { debug_color = albedo.rgb + surface.emission * albedo.rgb; }
            case 5u: { debug_color = 0.5 * (indirect + direct) + direct_specular; }
            case 6u: { debug_color = vec3<f32>(sky_visibility); }
            case 7u: { debug_color = vec3<f32>(roughness); }
            case 9u: { debug_color = vec3<f32>(first_local_visibility); }
            case 10u: {
                let motion = motion_vector(in);
                debug_color = vec3<f32>(
                    min(abs(motion) * 100.0, vec2<f32>(1.0)),
                    select(0.0, 0.6, motion.x < 0.0 || motion.y < 0.0),
                );
            }
            case 11u: { debug_color = vec3<f32>(screen_visibility); }
            case 12u: { debug_color = screen_bounce; }
            case 13u: { debug_color = indirect; }
            case 14u: {
                debug_color = mix(vec3<f32>(0.06, 0.02, 0.08), shown_volume_light, probe_volume.weight);
            }
            case 15u: {
                debug_color = mix(vec3<f32>(0.06, 0.02, 0.08), vec3<f32>(probe_volume.sky), probe_volume.weight);
            }
            case 17u: { debug_color = gi_shown.rgb; }
            case 18u: { debug_color = vec3<f32>(gi_shown.a); }
            case 20u: { debug_color = gi_nearest_shown; }
            case 24u: { debug_color = gi_diag_shown; }
            case 25u: { debug_color = gi_dominant_light; }
            case 26u: { debug_color = gi_dominant.xyz * 0.5 + vec3<f32>(0.5); }
            case 27u: { debug_color = vec3<f32>(gi_dominant.w, 0.05, 0.05); }
            case 29u: {
                let probe = gi_debug_probes(0u, camera.camera_pos.xyz, in.world_pos, true);
                debug_color = mix(vec3<f32>(0.02), probe.rgb, probe.a);
            }
            case 28u: {
                let along = length(gi_sky_from);
                debug_color = select(vec3<f32>(0.5), gi_sky_from / along * 0.5 + vec3<f32>(0.5), along > 1e-6);
            }
            case 21u, 22u, 23u: {
                let probe = gi_debug_probes(debug_mode - 21u, camera.camera_pos.xyz, in.world_pos, false);
                debug_color = mix(color * 0.25, probe.rgb, probe.a);
            }
            case 19u: {
                let palette = array<vec3<f32>, 6>(
                    vec3<f32>(0.9, 0.2, 0.2), vec3<f32>(0.2, 0.9, 0.2), vec3<f32>(0.2, 0.4, 0.95),
                    vec3<f32>(0.95, 0.85, 0.2), vec3<f32>(0.8, 0.3, 0.9), vec3<f32>(0.2, 0.9, 0.9),
                );
                if gi_cascade_shown.x < 0.0 {
                    debug_color = vec3<f32>(0.05);
                } else {
                    debug_color = palette[min(u32(gi_cascade_shown.x), 5u)] * mix(0.1, 1.0, gi_cascade_shown.y);
                }
            }
            case 16u: {
                let covered = probes.specular_weight;
                debug_color = mix(vec3<f32>(0.06, 0.02, 0.08), probes.diffuse / max(covered, 1e-4), covered);
            }
            default: { debug_color = vec3<f32>(1.0, 0.0, 1.0); }
        }
        var debug_out: FragmentOut;
        debug_out.color = vec4<f32>(debug_color, 1.0);
        debug_out.motion = motion_out(in);
        return debug_out;
    }

    var out: FragmentOut;
    if traced {
        let classic = classic_draw_distance_fade(in.world_pos);
        let air = atmosphere_terms(in.world_pos);
        let inscattered = mix(air.inscattered, classic.rgb, classic.a);
        let transmitted = air.transmitted * (1.0 - classic.a);
        color = color * transmitted + inscattered;
        let albedo_through_air = specular_albedo * transmitted;
        let scale = max(max(albedo_through_air.r, albedo_through_air.g), albedo_through_air.b);
        keep_reflection(&out, vec4<f32>(set_aside * transmitted, scale));
        out.surface = vec4<u32>(
            vec2<u32>(round(octahedral_encode(traced_normal) * 65535.0)),
            (u32(round(clamp(traced_roughness, 0.0, 1.0) * 255.0)) << 8u)
                | u32(round(clamp(probes.specular_weight, 0.0, 1.0) * 255.0)),
            pack_rgb565(albedo_through_air / max(scale, 1e-6)),
        );
    } else {
        let classic = classic_draw_distance_fade(in.world_pos);
        color = mix(apply_atmosphere(color, in.world_pos), classic.rgb, classic.a);
        out.surface = vec4<u32>(0u, 0u, 65535u, 0u);
    }
    out.color = vec4<f32>(color, coverage);
    if world_has(OFF_MOTION_VECTORS) {
        out.motion = motion_out(in);
    }
    return out;
}


fn classic_draw_distance_fade(world_pos: vec3<f32>) -> vec4<f32> {
    if surface_fade <= 0.0 || physical_atmosphere_active() {
        return vec4<f32>(0.0);
    }
    let behind = environment_sample(normalize(world_pos - camera.camera_pos.xyz), 0.0);
    return vec4<f32>(behind, surface_fade);
}

const IMPOSTOR_VIEWS: f32 = 8.0;
const IMPOSTOR_STRIPS: u32 = 4u;
const IMPOSTOR_CELL_TEXELS: f32 = 128.0;
const IMPOSTOR_LAST_MIP: f32 = 3.0;
const IMPOSTOR_DEPTH_REACH: f32 = 1.1;

struct ImpostorOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) corner_uv: vec2<f32>,
    @location(2) @interpolate(flat) cells: vec3<u32>,
    @location(3) @interpolate(flat) blend_fade: vec2<f32>,
    @location(4) current_clip: vec4<f32>,
    @location(5) previous_clip: vec4<f32>,
    @location(6) view_depth: f32,
    @location(7) @interpolate(flat) facing: vec2<f32>,
    @location(8) @interpolate(flat) half_width_yaw: vec2<f32>,
}

fn impostor_uv(slot: u32, view: u32, corner: vec2<f32>, mip: f32, atlas: vec2<f32>) -> vec2<f32> {
    let origin = vec2<f32>(f32((slot % IMPOSTOR_STRIPS) * 8u + view), f32(slot / IMPOSTOR_STRIPS));
    let rim = vec2<f32>(0.5 * exp2(ceil(mip)) / IMPOSTOR_CELL_TEXELS);
    return (origin + clamp(corner, rim, vec2<f32>(1.0) - rim)) * IMPOSTOR_CELL_TEXELS / atlas;
}

@vertex
fn vs_impostor(
    @builtin(vertex_index) index: u32,
    @location(3) center_fade: vec4<f32>,
    @location(4) size_slot: vec4<f32>,
) -> ImpostorOut {
    var out: ImpostorOut;
    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u));
    let position = corner - vec2<f32>(0.5);
    let corner_uv = vec2<f32>(corner.x, 1.0 - corner.y);
    let center = center_fade.xyz;
    let to_eye = camera.camera_pos.xyz - center;
    var facing = vec2<f32>(to_eye.x, to_eye.z);
    if dot(facing, facing) < 1e-8 {
        facing = vec2<f32>(0.0, 1.0);
    }
    facing = normalize(facing);
    let right = vec3<f32>(facing.y, 0.0, -facing.x);
    let world = center + right * (position.x * 2.0 * size_slot.x)
        + vec3<f32>(0.0, position.y * 2.0 * size_slot.y, 0.0);
    let world_pos = vec4<f32>(world, 1.0);
    out.clip_pos = camera.view_proj * world_pos;
    out.current_clip = temporal.unjittered_view_proj * world_pos;
    out.previous_clip = temporal.previous_view_proj * world_pos;
    out.view_depth = out.clip_pos.w;
    out.world_pos = world;
    let turn = (atan2(facing.x, facing.y) - size_slot.w) / 6.2831853 * IMPOSTOR_VIEWS;
    let wrapped = turn - floor(turn / IMPOSTOR_VIEWS) * IMPOSTOR_VIEWS;
    let first = u32(floor(wrapped)) % 8u;
    let slot = u32(size_slot.z + 0.5);
    out.corner_uv = corner_uv;
    out.cells = vec3<u32>(slot, first, (first + 1u) % 8u);
    out.blend_fade = vec2<f32>(fract(wrapped), center_fade.w);
    out.facing = facing;
    out.half_width_yaw = vec2<f32>(size_slot.x, size_slot.w);
    return out;
}

fn impostor_facing(mean: vec3<f32>, together: f32) -> vec3<f32> {
    let sun = normalize(camera.sun_dir.xyz);
    let along = dot(mean, sun);
    let across = mean - sun * along;
    let lit = mix(0.25, along, together);
    if dot(across, across) < 1e-6 {
        return mean;
    }
    return sun * lit + normalize(across) * sqrt(1.0 - lit * lit);
}

@fragment
fn fs_impostor(in: ImpostorOut) -> FragmentOut {
    let texels = (abs(dpdx(in.corner_uv)) + abs(dpdy(in.corner_uv))) * IMPOSTOR_CELL_TEXELS;
    let mip = clamp(0.5 * log2(max(texels.x * texels.y, 1e-6)) - 0.5, 0.0, IMPOSTOR_LAST_MIP);
    if lod_fade_noise(in.clip_pos) < in.blend_fade.y {
        discard;
    }
    let pick = screen_noise_2d(vec2<u32>(in.clip_pos.xy), u32(camera.projection.w));
    let atlas = vec2<f32>(textureDimensions(t_diffuse));
    let view = select(in.cells.y, in.cells.z, pick.x < in.blend_fade.x);
    let uv = impostor_uv(in.cells.x, view, in.corner_uv, mip, atlas);
    let albedo = textureSampleLevel(t_diffuse, s_diffuse, uv, mip);
    if pick.y >= smoothstep(0.08, 0.92, albedo.a) {
        discard;
    }
    let encoded = textureSampleLevel(t_surface_normal, s_diffuse, uv, mip);
    let mean_normal = encoded.rgb / albedo.a * 2.0 - vec3<f32>(1.0);
    let together = clamp(length(mean_normal), 0.0, 1.0);
    let captured = mean_normal / max(length(mean_normal), 1e-4);
    let yaw = in.half_width_yaw.y;
    let c = cos(yaw);
    let s = sin(yaw);
    let mean_facing = vec3<f32>(captured.x * c + captured.z * s, captured.y, -captured.x * s + captured.z * c);
    let normal = impostor_facing(mean_facing, together);
    let nearness = encoded.a / albedo.a * 2.0 - 1.0;
    let depth = nearness * IMPOSTOR_DEPTH_REACH * in.half_width_yaw.x;
    let texel = 2.0 * in.half_width_yaw.x / IMPOSTOR_CELL_TEXELS;
    let surface_pos = in.world_pos + vec3<f32>(in.facing.x, 0.0, in.facing.y) * depth
        + normal * texel * 2.0;
    var surface: VertOut;
    surface.clip_pos = in.clip_pos;
    surface.world_normal = normal;
    surface.uv = uv;
    surface.world_pos = surface_pos;
    surface.face_uv = vec4<f32>(0.0);
    surface.object_pos = surface_pos;
    surface.object_normal = normal;
    surface.unit_pos = vec3<f32>(0.0);
    surface.base_color = vec4<f32>(albedo.rgb / albedo.a, 1.0);
    surface.part_params = vec4<f32>(1.0, 1.0, 0.0, 0.0);
    surface.part_meta = vec4<u32>(1u, IMPOSTOR_STYLE, 0u, 0u);
    surface.view_depth = in.view_depth;
    surface.current_clip = in.current_clip;
    surface.previous_clip = in.previous_clip;
    surface.object_up = vec3<f32>(0.0, 1.0, 0.0);
    return shade_fragment(surface);
}
