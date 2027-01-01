struct WaterFrame {
    time: vec4<f32>,
    screen: vec4<f32>,
    depth_params: vec4<f32>,
    ocean: array<vec4<f32>, 3>,
    ripples: vec4<f32>,
}

struct WaterBody {
    extinction: vec4<f32>,
    scatter: vec4<f32>,
    surface: vec4<f32>,
    look: vec4<f32>,
    scatter_color: vec4<f32>,
    foam_color: vec4<f32>,
    waves: vec4<f32>,
    sea: vec4<f32>,
    level: vec4<f32>,
}

@group(1) @binding(1) var t_diffuse: texture_2d<f32>;
@group(1) @binding(2) var s_diffuse: sampler;
@group(2) @binding(0) var<uniform> frame: WaterFrame;
@group(2) @binding(1) var t_scene: texture_2d<f32>;
@group(2) @binding(2) var s_scene: sampler;
@group(2) @binding(3) var t_depth: texture_2d<f32>;
@group(2) @binding(4) var t_ocean: texture_2d_array<f32>;
@group(2) @binding(5) var s_ocean: sampler;
@group(2) @binding(6) var<storage, read> water_bodies: array<WaterBody>;
@group(2) @binding(7) var t_heights: texture_2d<f32>;
@group(2) @binding(8) var t_flow: texture_2d<f32>;
@group(2) @binding(9) var t_ripples: texture_2d<f32>;

var<private> water: WaterBody;

const OCEAN_SIZE: f32 = 256.0;
const OCEAN_CASCADES: u32 = 3u;
const DISPLACED_CASCADES: u32 = 2u;
const CASCADE_CUTOFF_LEVEL: f32 = 5.5;
const WATER_ROUGHNESS: f32 = 0.045;
const MAX_ROUGHNESS: f32 = 0.55;
const WATER_F0: f32 = 0.02;
const WATER_ETA: f32 = 0.75188;
const DETAIL_DISTANCE: f32 = 168.0;
const SSR_DISTANCE: f32 = 672.0;
const SSR_STEPS: i32 = 10;
const SSR_REDUCED_STEPS: i32 = 7;
const SSR_REDUCED_GROWTH: f32 = 2.45;
const SSR_REFINE_STEPS: i32 = 3;
const SSR_STEP_GROWTH: f32 = 1.85;
const SSR_BIAS: f32 = 0.014;
const SSR_MIN_REFLECTANCE: f32 = 0.035;
const SSR_TRACE_DETAIL: f32 = 0.35;
const SSR_DISTORTION: f32 = 0.04;
const LOCAL_LIGHT_ROUGHNESS: f32 = 0.11;
const PIXEL_ANGLE: f32 = 1.1547;
const FOAM_MAX: f32 = 0.82;
const TAU: f32 = 6.2831853;
// Must match `terrain::water::WATER_PAGE`.
const WATER_PAGE: f32 = 19.0;
const FALL_GRAVITY: f32 = 9.81;
const FALL_START: f32 = 2.0;
const FALL_FASTEST: f32 = 20.0;
const FALL_PATTERN: f32 = 13.0;
const FALL_ON: f32 = 10.0;
const SLIDE_SPEED: f32 = 4.6;
const SLIDE_TO: f32 = 1.5;
const REFRACTION_MAX_UV: f32 = 0.045;
const REFLECTION_HORIZON: f32 = 0.025;
const LIGHT_PROBE_LIFT: f32 = 0.14;
const FACING_MIN: f32 = 0.02;
const FILM: f32 = 0.05;
const BODY_SCATTER: f32 = 0.45;
const FRESNEL_ROUGHNESS: f32 = 0.2;
const CREST_GLOW: f32 = 0.25;

struct VertIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
}

struct VertOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) wave_fade: f32,
    @location(2) rest: vec2<f32>,
    @location(3) current_clip: vec4<f32>,
    @location(4) previous_clip: vec4<f32>,
    @location(5) rest_height: f32,
    @location(6) page: vec3<f32>,
    @location(7) @interpolate(flat) body: u32,
    @location(8) tilt: vec2<f32>,
}

struct SheetIn {
    @builtin(vertex_index) index: u32,
    @location(0) place: vec4<f32>,
    @location(1) page: vec3<f32>,
    @location(2) body: u32,
    @location(3) morph: vec2<f32>,
}

struct WaterOut {
    @location(0) color: vec4<f32>,
    @location(2) motion: vec4<f32>,
}

fn to_waves(v: vec2<f32>) -> vec2<f32> {
    let turn = water.sea.xy;
    return vec2<f32>(turn.x * v.x + turn.y * v.y, turn.x * v.y - turn.y * v.x);
}

fn from_waves(v: vec2<f32>) -> vec2<f32> {
    let turn = water.sea.xy;
    return vec2<f32>(turn.x * v.x - turn.y * v.y, turn.x * v.y + turn.y * v.x);
}

fn ocean_uv(rest: vec2<f32>, cascade: u32) -> vec2<f32> {
    return to_waves(rest) * frame.ocean[cascade].x;
}

fn ocean_texel(cascade: u32) -> f32 {
    return 1.0 / (frame.ocean[cascade].x * OCEAN_SIZE);
}

fn ocean_displacement(rest: vec2<f32>, spacing: f32) -> vec3<f32> {
    var displacement = vec3<f32>(0.0);
    for (var c = 0u; c < DISPLACED_CASCADES; c++) {
        let lod = max(log2(spacing / ocean_texel(c)), 0.0);
        if lod < 7.0 {
            let keep = (1.0 - smoothstep(5.0, 7.0, lod)) * water.waves[c];
            displacement += textureSampleLevel(t_ocean, s_ocean, ocean_uv(rest, c), c, lod).xyz * keep;
        }
    }
    let along = from_waves(displacement.xz) * water.waves.w;
    return vec3<f32>(along.x, displacement.y, along.y);
}

fn ripples_at(rest: vec2<f32>) -> vec4<f32> {
    let uv = (rest - frame.ripples.xy) * frame.ripples.z;
    if frame.ripples.w < 0.5 || any(uv <= vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0)) {
        return vec4<f32>(0.0);
    }
    return textureSampleLevel(t_ripples, s_scene, uv, 0.0);
}

fn ripple_slope(rest: vec2<f32>) -> vec3<f32> {
    let uv = (rest - frame.ripples.xy) * frame.ripples.z;
    if any(uv <= vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0)) {
        return vec3<f32>(0.0);
    }
    let inv_dim = 1.0 / f32(textureDimensions(t_ripples).x);
    let step = inv_dim / frame.ripples.z;
    let east = textureSampleLevel(t_ripples, s_scene, min(uv + vec2<f32>(inv_dim, 0.0), vec2<f32>(1.0)), 0.0);
    let west = textureSampleLevel(t_ripples, s_scene, max(uv - vec2<f32>(inv_dim, 0.0), vec2<f32>(0.0)), 0.0);
    let south = textureSampleLevel(t_ripples, s_scene, min(uv + vec2<f32>(0.0, inv_dim), vec2<f32>(1.0)), 0.0);
    let north = textureSampleLevel(t_ripples, s_scene, max(uv - vec2<f32>(0.0, inv_dim), vec2<f32>(0.0)), 0.0);
    return vec3<f32>(
        vec2<f32>(east.x - west.x, south.x - north.x) / (2.0 * step),
        0.25 * (east.z + west.z + south.z + north.z),
    );
}

@vertex
fn vs_main(in: VertIn, @builtin(instance_index) body: u32) -> VertOut {
    var out: VertOut;
    water = water_bodies[body];
    var world = mesh.model * vec4<f32>(in.position, 1.0);
    let edge = min(min(in.uv.x, 1.0 - in.uv.x), min(in.uv.y, 1.0 - in.uv.y));
    let wave_fade = smoothstep(0.0, 0.07, edge);
    let rest = world.xz;
    let extent = max(length(mesh.model[0].xyz), length(mesh.model[2].xyz));
    var lift = vec3<f32>(0.0);
    if in.normal.x > 0.0 {
        lift = ocean_displacement(rest, extent * in.normal.x);
        lift.y += ripples_at(rest).x;
        lift *= wave_fade;
    }
    world = vec4<f32>(world.xyz + lift, world.w);
    out.clip_pos = camera.view_proj * world;
    out.current_clip = temporal.unjittered_view_proj * world;
    var previous = mesh.previous_model * vec4<f32>(in.position, 1.0);
    previous = vec4<f32>(previous.xyz + lift, previous.w);
    out.previous_clip = temporal.previous_view_proj * previous;
    out.world_pos = world.xyz;
    out.wave_fade = wave_fade;
    out.rest = rest;
    out.rest_height = world.y - lift.y;
    out.page = vec3<f32>(0.0);
    out.body = body;
    out.tilt = vec2<f32>(0.0);
    return out;
}

fn page_height(at: vec2<f32>) -> f32 {
    let low = floor(at);
    let t = at - low;
    let texel = vec2<i32>(low);
    let a = textureLoad(t_heights, texel, 0).r;
    let b = textureLoad(t_heights, texel + vec2<i32>(1, 0), 0).r;
    let c = textureLoad(t_heights, texel + vec2<i32>(0, 1), 0).r;
    let d = textureLoad(t_heights, texel + vec2<i32>(1, 1), 0).r;
    return mix(mix(a, b, t.x), mix(c, d, t.x), t.y);
}

fn page_flow(at: vec2<f32>) -> vec4<f32> {
    let uv = (at + 0.5) / vec2<f32>(textureDimensions(t_flow));
    return textureSampleLevel(t_flow, s_scene, uv, 0.0);
}

fn waves_over(depth: f32) -> f32 {
    return smoothstep(0.0, max(water.sea.z * 7.0, 0.35), depth);
}

struct Surf {
    lift: f32,
    front: f32,
    wash: f32,
}

fn surf_at(rest: vec2<f32>, depth: f32, to_shore: f32) -> Surf {
    var out: Surf;
    let height = water.level.y;
    let reach = height * 9.0;
    if height < 0.005 || depth > reach || depth < -height * 1.5 {
        return out;
    }
    let late = value_noise(rest * 0.045) * 1.4 + value_noise(rest * 0.19) * 0.25;
    let phase = water.level.z + to_shore * water.foam_color.w + late;
    let turn = fract(phase);
    let strength = 0.5
        + 0.5 * value_noise(vec2<f32>(floor(phase) * 1.7, rest.x * 0.02 + rest.y * 0.017));
    let grown = (1.0 - smoothstep(reach * 0.35, reach, depth)) * strength;
    let rise = smoothstep(0.0, 0.3, turn) * (1.0 - smoothstep(0.3, 0.95, turn));
    out.lift = height * grown * (rise - 0.3);
    let breaking = 1.0 - smoothstep(height * 0.8, height * 3.2, depth);
    out.front = breaking * strength * smoothstep(0.08, 0.24, turn) * (1.0 - smoothstep(0.3, 0.5, turn));
    out.wash = breaking * strength * smoothstep(0.25, 0.35, turn) * (1.0 - smoothstep(0.45, 0.95, turn));
    return out;
}

@vertex
fn vs_sheet(in: SheetIn) -> VertOut {
    var out: VertOut;
    water = water_bodies[in.body];
    let row = u32(in.place.w) + 1u;
    let spacing = in.place.z;
    let step = vec2<f32>(f32(in.index % row), f32(in.index / row));
    let paged = in.page.z > 0.0;
    let level = water.sea.w;
    var at = in.place.xy + step * spacing;
    var height = level;
    if paged {
        height += page_height(in.page.xy + step * spacing * in.page.z);
    }
    let far = distance(camera.camera_pos.xyz, vec3<f32>(at.x, height, at.y));
    let odd = fract(at / spacing * 0.5) * 2.0;
    at -= odd * spacing * smoothstep(in.morph.x, in.morph.y, far);
    let texel = in.page.xy + (at - in.place.xy) * in.page.z;
    var fade = 1.0;
    if paged {
        height = level + page_height(texel);
        fade = waves_over(page_flow(texel).w + water.level.x);
    }
    var lift = ocean_displacement(at, spacing) * fade;
    out.tilt = vec2<f32>(0.0);
    if paged {
        let across = vec2<f32>(max(spacing * in.page.z, 1.0));
        let corner = floor(in.page.xy / WATER_PAGE) * WATER_PAGE;
        let low = max(texel - across, corner);
        let high = min(texel + across, corner + WATER_PAGE - 1.0);
        out.tilt = vec2<f32>(
            page_height(vec2<f32>(high.x, texel.y)) - page_height(vec2<f32>(low.x, texel.y)),
            page_height(vec2<f32>(texel.x, high.y)) - page_height(vec2<f32>(texel.x, low.y)),
        ) / (high - low) * in.page.z;
        let there = page_flow(texel);
        lift.y += surf_at(at, there.w + water.level.x, there.x).lift;
        let steepness = length(out.tilt);
        let leaps = smoothstep(0.9, 3.0, steepness) * (0.55 + far * 0.006);
        lift -= vec3<f32>(out.tilt.x, 0.0, out.tilt.y) * leaps / max(steepness, 1.0e-3);
    }
    lift.y += ripples_at(at).x;
    let world = vec4<f32>(at.x + lift.x, height + lift.y, at.y + lift.z, 1.0);
    out.clip_pos = camera.view_proj * world;
    out.current_clip = temporal.unjittered_view_proj * world;
    out.previous_clip = temporal.previous_view_proj * world;
    out.world_pos = world.xyz;
    out.wave_fade = fade;
    out.rest = at;
    out.rest_height = height;
    out.page = vec3<f32>(texel, select(0.0, 1.0, paged));
    out.body = in.body;
    return out;
}

struct Flow {
    moving: bool,
    near: vec2<f32>,
    other: vec2<f32>,
    weights: vec2<f32>,
    rough: f32,
}

const FLOW_SECONDS: f32 = 1.5;

fn flow_of(rest: vec2<f32>, velocity: vec2<f32>, foam: f32) -> Flow {
    var out: Flow;
    let speed = length(velocity);
    out.moving = speed > 0.02;
    if !out.moving {
        return out;
    }
    let turn = frame.time.x / FLOW_SECONDS + value_noise(rest * 0.21) * 1.7;
    let phase = fract(turn);
    let after = fract(turn + 0.5);
    out.near = velocity * (phase - 0.5) * FLOW_SECONDS;
    out.other = velocity * (after - 0.5) * FLOW_SECONDS;
    let share = 1.0 - abs(2.0 * phase - 1.0);
    let shares = vec2<f32>(share, 1.0 - share);
    out.weights = shares / length(shares);
    out.rough = min(speed * 0.35 + foam * 2.0, 3.0);
    return out;
}

struct OceanSurface {
    normal: vec3<f32>,
    swell: vec3<f32>,
    roughness: f32,
    crest: f32,
    foam: f32,
}

fn ocean_surface(
    rest: vec2<f32>,
    tilt: vec2<f32>,
    wave_fade: f32,
    footprint: f32,
    flow: Flow,
) -> OceanSurface {
    let grad_x = to_waves(dpdx(rest));
    let grad_y = to_waves(dpdy(rest));
    let level = 1.0 / (1.0 + 2.0 * dot(tilt, tilt));
    var slope = vec2<f32>(0.0);
    var stretch = vec2<f32>(0.0);
    var swell = vec4<f32>(0.0);
    var height = 0.0;
    var foam = 0.0;
    var lost = 0.0;
    for (var c = 0u; c < OCEAN_CASCADES; c++) {
        let info = frame.ocean[c];
        let gx = grad_x * info.x;
        let gy = grad_y * info.x;
        let texels = max(
            sqrt(max(length(gx), 1.0e-8) * max(length(gy), 1.0e-8)),
            footprint * info.x,
        ) * OCEAN_SIZE;
        let mip = log2(max(texels, 1.0e-4));
        lost += info.y * water.waves[c] * water.waves[c] * smoothstep(1.5, 5.5, mip);
        if mip > CASCADE_CUTOFF_LEVEL {
            continue;
        }
        let weight = select(1.0 + flow.rough, wave_fade, c == 0u) * water.waves[c] * level;
        var uv = ocean_uv(rest, c);
        var s: vec4<f32>;
        if flow.moving {
            uv = ocean_uv(rest - flow.near, c);
            let other = ocean_uv(rest - flow.other, c) + vec2<f32>(0.37, 0.61);
            s = textureSampleGrad(t_ocean, s_ocean, uv, c + OCEAN_CASCADES, gx, gy) * flow.weights.x
                + textureSampleGrad(t_ocean, s_ocean, other, c + OCEAN_CASCADES, gx, gy) * flow.weights.y;
        } else {
            s = textureSampleGrad(t_ocean, s_ocean, uv, c + OCEAN_CASCADES, gx, gy);
        }
        s = vec4<f32>(from_waves(s.xy), s.zw * water.waves.w) * weight;
        slope += s.xy;
        stretch += s.zw;
        if c == 0u {
            swell = s;
        }
        if c == 0u {
            let d = textureSampleGrad(t_ocean, s_ocean, uv, c, gx, gy);
            height += d.y * weight;
            foam += d.w;
        }
    }
    var out: OceanSurface;
    out.normal = normalize(vec3<f32>(
        -slope.x / max(1.0 + stretch.x, 0.25) - tilt.x,
        1.0,
        -slope.y / max(1.0 + stretch.y, 0.25) - tilt.y,
    ));
    out.swell = normalize(vec3<f32>(
        -swell.x / max(1.0 + swell.z, 0.25) - tilt.x,
        1.0,
        -swell.y / max(1.0 + swell.w, 0.25) - tilt.y,
    ));
    let base = max(WATER_ROUGHNESS, water.look.x);
    let alpha = sqrt(base * base * base * base + lost);
    out.roughness = min(sqrt(alpha), max(MAX_ROUGHNESS, water.look.x));
    out.crest = clamp(height / max(2.0 * water.sea.z, 1.0e-3), -1.0, 1.0);
    out.foam = clamp(foam, 0.0, 1.0);
    return out;
}

fn face_viewer(n: vec3<f32>, view: vec3<f32>) -> vec3<f32> {
    let facing = dot(n, view);
    if facing >= FACING_MIN {
        return n;
    }
    return normalize(n + view * (FACING_MIN - facing));
}

fn hash21(p: vec2<f32>) -> f32 {
    let q = bitcast<vec2<u32>>(vec2<i32>(p));
    var h = (q.x * 0x27d4eb2du) ^ ((q.y + 0x9e3779b9u) * 0x165667b1u);
    h ^= h >> 15u;
    h *= 0x2c1b3c6du;
    h ^= h >> 12u;
    h *= 0x297a2d39u;
    h ^= h >> 15u;
    return f32(h) * (1.0 / 4294967296.0);
}

fn value_noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash21(cell);
    let b = hash21(cell + vec2<f32>(1.0, 0.0));
    let c = hash21(cell + vec2<f32>(0.0, 1.0));
    let d = hash21(cell + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn foam_noise(metres: vec2<f32>, t: f32, detail: f32) -> f32 {
    let p = metres / 0.28;
    let fine = clamp(detail, 0.0, 1.0);
    var value = value_noise(p * 0.12 + vec2<f32>(t * 0.05, t * -0.04))
        * (0.55 + 0.45 * (1.0 - fine));
    if fine > 0.02 {
        value += value_noise(p * 0.29 + vec2<f32>(t * -0.09, t * 0.07)) * 0.30 * fine;
        value += value_noise(p * 0.64 + vec2<f32>(t * 0.14, t * 0.11)) * 0.15 * fine;
    }
    return value;
}


fn carried(rest: vec2<f32>, flow: Flow, t: f32, detail: f32) -> f32 {
    if !flow.moving {
        return foam_noise(rest * 2.3, t * 0.4, detail);
    }
    let near = rest - flow.near;
    let other = rest - flow.other + vec2<f32>(8.3, 3.1);
    let broad = (foam_noise(near * 2.3, t * 0.4, detail) - 0.5) * flow.weights.x
        + (foam_noise(other * 2.3, t * 0.4, detail) - 0.5) * flow.weights.y;
    let fine = (value_noise(near * 9.0) - 0.5) * flow.weights.x
        + (value_noise(other * 9.0) - 0.5) * flow.weights.y;
    return 0.5 + broad + fine * 0.35 * detail;
}

fn white_water(pattern: f32, amount: f32) -> f32 {
    let least = mix(1.0, 0.24, clamp(amount, 0.0, 1.0));
    return smoothstep(least, least + 0.3, pattern) * smoothstep(0.0, 0.12, amount);
}

fn strands(at: vec2<f32>, detail: f32) -> f32 {
    var value = value_noise(at * vec2<f32>(1.7, 0.33)) * 0.5;
    value += value_noise(at * vec2<f32>(5.3, 0.8) + vec2<f32>(11.0, 3.0)) * 0.32;
    value += mix(0.5, value_noise(at * vec2<f32>(15.0, 1.9) + vec2<f32>(5.0, 23.0)), detail) * 0.18;
    return value;
}

fn fall_speed(drop: f32) -> f32 {
    let from_rest = drop + FALL_START * FALL_START / (2.0 * FALL_GRAVITY);
    let share = 2.0 * FALL_GRAVITY / (FALL_FASTEST * FALL_FASTEST);
    return FALL_FASTEST * sqrt(1.0 - exp(-share * from_rest));
}

fn fall_time(drop: f32) -> f32 {
    let from_rest = drop + FALL_START * FALL_START / (2.0 * FALL_GRAVITY);
    let u = min(from_rest * FALL_GRAVITY / (FALL_FASTEST * FALL_FASTEST), 60.0);
    return acosh(max(exp(u), 1.0)) * FALL_FASTEST / FALL_GRAVITY;
}

fn falling(position: vec3<f32>, tilt: vec2<f32>, drop: f32, detail: f32) -> f32 {
    let falls = smoothstep(0.0, SLIDE_TO, drop);
    var value = 0.0;
    if falls < 1.0 {
        value += down_face(position, tilt, position.y + frame.time.x * SLIDE_SPEED, detail) * (1.0 - falls);
    }
    if falls > 0.0 {
        let edge = position.y + drop;
        let dropped = (frame.time.x - fall_time(drop) + edge / FALL_ON) * FALL_PATTERN;
        value += down_face(position, tilt, dropped, detail) * falls;
    }
    return value;
}

fn down_face(position: vec3<f32>, tilt: vec2<f32>, dropped: f32, detail: f32) -> f32 {
    let faces = tilt * tilt / max(dot(tilt, tilt), 1.0e-6);
    let along_x = smoothstep(0.3, 0.7, faces.x);
    var value = 0.0;
    if along_x > 0.0 {
        value += strands(vec2<f32>(position.z, dropped), detail) * along_x;
    }
    if along_x < 1.0 {
        value += strands(vec2<f32>(position.x, dropped), detail) * (1.0 - along_x);
    }
    return value;
}

fn view_rect() -> vec4<f32> {
    if camera.viewport.z <= 0.0 || camera.viewport.w <= 0.0 {
        return vec4<f32>(0.0, 0.0, 1.0, 1.0);
    }
    return camera.viewport;
}

fn ndc_to_uv(ndc: vec2<f32>) -> vec2<f32> {
    let rect = view_rect();
    return rect.xy + (vec2<f32>(ndc.x, -ndc.y) * 0.5 + vec2<f32>(0.5)) * rect.zw;
}

fn clamp_to_view(uv: vec2<f32>) -> vec2<f32> {
    let rect = view_rect();
    let inset = frame.screen.zw * 1.5;
    return clamp(uv, rect.xy + inset, rect.xy + rect.zw - inset);
}

fn nearest_depth(pixel: vec2<i32>) -> f32 {
    return textureLoad(t_depth, pixel, 0).r;
}

fn linear_dist(depth: f32) -> f32 {
    return frame.depth_params.y / max(depth + frame.depth_params.x, 1e-7);
}

fn march_jitter(pixel: vec2<f32>) -> f32 {
    let p = pixel + vec2<f32>(5.588238 * frame.time.w);
    return fract(52.982919 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

fn across_pixel(roughness: f32, normal: vec3<f32>) -> f32 {
    let across = dpdx(normal);
    let down = dpdy(normal);
    let turn = min(0.5 * (dot(across, across) + dot(down, down)), 0.18);
    return sqrt(sqrt(pow(roughness, 4.0) + turn));
}

fn screen_reflection(world_pos: vec3<f32>, dir: vec3<f32>, jitter: f32, distortion: vec2<f32>) -> vec4<f32> {
    var travelled = 0.0;
    var step = 0.252 * (0.55 + 0.9 * jitter);
    var previous = 0.0;
    let clip_start = camera.view_proj * vec4<f32>(world_pos, 1.0);
    let clip_dir = camera.view_proj * vec4<f32>(dir, 0.0);
    let reduced = frame.depth_params.z < 2.5;
    let steps = select(SSR_STEPS, SSR_REDUCED_STEPS, reduced);
    let growth = select(SSR_STEP_GROWTH, SSR_REDUCED_GROWTH, reduced);
    let rect = view_rect();
    let px_scale = vec2<f32>(0.5, -0.5) * rect.zw * frame.screen.xy;
    let px_bias = (rect.xy + 0.5 * rect.zw) * frame.screen.xy;
    for (var i = 0; i < steps; i = i + 1) {
        travelled += step;
        step *= growth;
        let clip = clip_start + clip_dir * travelled;
        if (clip.w <= 0.0) {
            break;
        }
        let inv_w = 1.0 / clip.w;
        let ndc = clip.xyz * inv_w;
        if (abs(ndc.x) > 1.0 || abs(ndc.y) > 1.0) {
            break;
        }
        let stored = nearest_depth(vec2<i32>(ndc.xy * px_scale + px_bias));
        if (stored > ndc.z) {
            let local = vec2<f32>(ndc.x * 0.5 + 0.5, -ndc.y * 0.5 + 0.5);
            let suv = rect.xy + local * rect.zw;
            let ray_distance = linear_dist(ndc.z);
            let scene_distance = linear_dist(stored);
            if (ray_distance > scene_distance + SSR_BIAS + scene_distance * 0.002) {
                let thickness = clamp(travelled - previous, 1.68, 16.8);
                let sample_pos = world_pos + dir * travelled;
                let hit = camera.camera_pos.xyz
                    + (sample_pos - camera.camera_pos.xyz)
                        * (scene_distance / max(ray_distance, 1.0e-4));
                if (hit.y < world_pos.y - 0.07) {
                    break;
                }
                if (ray_distance - scene_distance < thickness) {
                    var near = previous;
                    var far = travelled;
                    var found = vec3<f32>(suv, ndc.z);
                    for (var r = 0; r < SSR_REFINE_STEPS; r = r + 1) {
                        let mid = 0.5 * (near + far);
                        let probe_clip = clip_start + clip_dir * mid;
                        if probe_clip.w <= 0.0 {
                            break;
                        }
                        let probe_ndc = probe_clip.xyz / probe_clip.w;
                        let probe_local = vec2<f32>(probe_ndc.x * 0.5 + 0.5, -probe_ndc.y * 0.5 + 0.5);
                        let probe = vec3<f32>(rect.xy + probe_local * rect.zw, probe_ndc.z);
                        let depth = nearest_depth(vec2<i32>(clamp_to_view(probe.xy) * frame.screen.xy));
                        if depth > probe.z && linear_dist(probe.z) > linear_dist(depth) + SSR_BIAS {
                            far = mid;
                            found = probe.xyz;
                        } else {
                            near = mid;
                        }
                    }
                    let edge = min(min(local.x, 1.0 - local.x), min(local.y, 1.0 - local.y));
                    let border = smoothstep(0.0, 0.12, edge);
                    return vec4<f32>(textureSampleLevel(t_scene, s_scene, clamp_to_view(found.xy + distortion), 0.0).rgb, border);
                }
                break;
            }
        }
        previous = travelled;
    }
    return vec4<f32>(0.0);
}

fn through_water(path: f32) -> vec3<f32> {
    let left = exp(-water.extinction.xyz * min(path, 400.0));
    let hue = water.scatter.z / max(water.scatter.y, 1.0e-3);
    let bluest = max(hue * hue, 1.0) + left.y * left.y;
    return vec3<f32>(left.xy, min(left.z, left.y * bluest));
}

@fragment
fn fs_main(in: VertOut) -> WaterOut {
    water = water_bodies[in.body];
    var page = vec4<f32>(0.0, 0.0, 0.0, 1.0e3);
    if in.page.z > 0.5 {
        page = page_flow(in.page.xy);
        if page.w < -4.0 {
            discard;
        }
    }
    let to_shore = page.x;
    if water.level.w > 0.5 {
        page.x = 0.0;
    }
    let drop = max(page.z - 1.0, 0.0);
    page.z = min(page.z, 1.0);
    let flow = flow_of(in.rest, page.xy, page.z);
    let uv = clamp(in.clip_pos.xy * frame.screen.zw, vec2<f32>(0.0), vec2<f32>(1.0));
    let eye = camera.camera_pos.xyz;
    let view = normalize(eye - in.world_pos);
    let cam_dist = distance(eye, in.world_pos);
    let elapsed = frame.time.x;
    let detail_fade = clamp(1.0 - cam_dist * (1.0 / DETAIL_DISTANCE), 0.0, 1.0);
    let surface_footprint = cam_dist * (PIXEL_ANGLE * frame.screen.w) / max(abs(view.y), 0.02);
    var stirred = vec3<f32>(0.0);
    if frame.ripples.w > 0.5 {
        stirred = ripple_slope(in.rest);
    }
    let waves = ocean_surface(
        in.rest,
        in.tilt + stirred.xy,
        in.wave_fade,
        cam_dist * PIXEL_ANGLE * frame.screen.w,
        flow,
    );
    let geo = waves.swell;
    let over = eye - vec3<f32>(in.rest.x, in.rest_height, in.rest.y);
    let behind = over.y < dot(over.xz, in.tilt);
    let submerged = behind && (in.page.z < 0.5 || frame.time.y > 0.5);
    let side = select(1.0, -1.0, submerged);
    let facing_geo = face_viewer(geo * side, view);
    let detailed = face_viewer(waves.normal * side, view);
    let flat_normal = detailed;
    let sparkle_roughness = waves.roughness;
    let sheen_roughness = sparkle_roughness;
    let mirror_roughness = across_pixel(sheen_roughness, waves.normal);

    let surface_depth = linear_dist(in.clip_pos.z);
    let ray_scale = cam_dist / max(surface_depth, 1.0e-4);
    let straight_depth = nearest_depth(vec2<i32>(uv * frame.screen.xy));
    let floor_eye_depth = linear_dist(straight_depth);
    let view_path = max(floor_eye_depth - surface_depth, 0.0);
    let floor_pos = eye + normalize(in.world_pos - eye) * (floor_eye_depth * ray_scale);
    let steepness = length(in.tilt);
    let fallen = smoothstep(0.35, 1.3, steepness);
    let sloped = dot(floor_pos.xz - in.world_pos.xz, in.tilt) * fallen;
    let floor_depth = max(in.world_pos.y + sloped - floor_pos.y, select(0.0, fallen, behind));
    let floor_face = cross(dpdx(floor_pos), dpdy(floor_pos));
    let upright = 1.0 - smoothstep(0.35, 0.65, abs(floor_face.y) / max(length(floor_face), 1.0e-9));
    let aside = distance(floor_pos.xz, in.world_pos.xz) * 2.5;
    let foam_depth = max(floor_depth, aside * upright);
    let floor_footprint = surface_footprint
        * clamp(floor_eye_depth / max(surface_depth, 1.0e-4), 1.0, 40.0);

    let sun = normalize(camera.sun_dir.xyz);
    let sun_elevation = max(sun.y, 0.0);
    let sun_path = min(floor_depth / max(sun_elevation, 0.2), 56.0);
    let transmittance = through_water(view_path + sun_path);
    let body_transmittance = through_water(view_path);
    let floor_visible = !submerged && max(transmittance.x, max(transmittance.y, transmittance.z)) > 0.004;

    let refract_dir = refract(-view, detailed, select(WATER_ETA, 1.0 / WATER_ETA, submerged));
    let total_internal = dot(refract_dir, refract_dir) < 1.0e-6;
    let refract_ray = select(normalize(refract_dir), -view, total_internal);
    var scene = vec3<f32>(0.0);
    var scene_pos = floor_pos;
    if floor_visible {
        let travel = min(view_path, 15.0) * water.surface.z;
        let bent = in.world_pos + refract_ray * travel;
        let bent_clip = camera.view_proj * vec4<f32>(bent, 1.0);
        let bent_uv = select(
            uv,
            ndc_to_uv(bent_clip.xy / bent_clip.w),
            bent_clip.w > 0.0,
        );
        let offset = bent_uv - uv;
        let offset_length = length(offset);
        let limited = select(
            offset,
            offset * (REFRACTION_MAX_UV / max(offset_length, 1.0e-6)),
            offset_length > REFRACTION_MAX_UV,
        );
        let candidate_uv = clamp_to_view(uv + limited);
        let candidate_depth = nearest_depth(vec2<i32>(candidate_uv * frame.screen.xy));
        let candidate_dist = linear_dist(candidate_depth);
        let straight_ray = (in.world_pos - eye) / max(surface_depth, 1.0e-4);
        let bent_ray = (bent - eye) / max(bent_clip.w, 1.0e-4);
        let bent_share = length(limited) / max(offset_length, 1.0e-6);
        let candidate_pos = eye + mix(straight_ray, bent_ray, bent_share) * candidate_dist;
        let refract_valid = candidate_dist > surface_depth - 0.014
            && (submerged || candidate_pos.y < max(in.world_pos.y, in.rest_height) + 0.02);
        if refract_valid {
            scene_pos = candidate_pos;
        }
        let refract_uv = select(uv, candidate_uv, refract_valid);
        let spread = (refract_uv - uv) * water.surface.w;
        if refract_valid && dot(spread, spread) > 1e-10 {
            scene = vec3<f32>(
                textureSampleLevel(t_scene, s_scene, clamp_to_view(refract_uv - spread), 0.0).r,
                textureSampleLevel(t_scene, s_scene, refract_uv, 0.0).g,
                textureSampleLevel(t_scene, s_scene, clamp_to_view(refract_uv + spread), 0.0).b,
            );
        } else {
            scene = textureSampleLevel(t_scene, s_scene, refract_uv, 0.0).rgb;
        }
        scene = without_air(scene, scene_pos);
    }

    let realistic_lighting = camera.lighting_params.x > 0.5;
    let light_pos = vec3<f32>(
        in.world_pos.x,
        max(in.world_pos.y, in.rest_height) + LIGHT_PROBE_LIFT,
        in.world_pos.z,
    );
    var sun_visibility = 0.0;
    if max3(camera.key_color.rgb) > 0.0 {
        sun_visibility = sun_shadow_water(in.world_pos, geo, in.clip_pos.xy) * cloud_shadow(in.world_pos);
    }
    var light_volume = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    if realistic_lighting {
        light_volume.a = legacy_light_grid_sky(light_pos + geo * 1.68);
    } else {
        light_volume = legacy_light_grid_sample(light_pos + geo * 1.68);
    }
    let sky_visibility = select(
        1.0,
        mix(1.0, light_volume.a, camera.light_grid_size.w),
        realistic_lighting,
    );
    let visibility = sun_visibility * select(light_volume.a, 1.0, realistic_lighting);

    var ambient_light: vec3<f32>;
    var water_sky = sky_visibility;
    if realistic_lighting {
        let sky_fill = environment_diffuse(geo) * camera.lighting_params.z * 0.20;
        ambient_light = mix(camera.indoor_ambient.rgb, camera.ambient.rgb, sky_visibility)
            + sky_fill * sky_visibility;
        let volume = probe_volume_light(light_pos, geo, view);
        if volume.weight > 0.0 {
            let volume_light = volume.irradiance
                + (camera.ambient.rgb + sky_fill) * volume.sky
                + camera.indoor_ambient.rgb * (1.0 - volume.sky);
            ambient_light = mix(ambient_light, volume_light, volume.weight);
            water_sky *= mix(1.0, volume.sky, volume.weight);
        }
    } else {
        let fill = max(normalize(vec3<f32>(-sun.x, 0.35, -sun.z)).y, 0.0);
        ambient_light = camera.ambient.rgb
            + light_volume.rgb
            + fill * camera.fill_color.rgb;
    }
    let sun_irradiance = max(dot(geo, sun), 0.0) * visibility * camera.key_color.rgb;

    let n_dot_v = clamp(dot(flat_normal, view), 1.0e-4, 1.0);
    let f0 = vec3<f32>(WATER_F0);
    let local = accumulate_local_lights(
        in.world_pos,
        vec4<f32>(0.0),
        detailed,
        facing_geo,
        facing_geo,
        NOT_ROUND,
        in.world_pos,
        view,
        f0,
        max(sparkle_roughness, LOCAL_LIGHT_ROUGHNESS),
        in.clip_pos.xy,
        1u,
        false,
        surface_layers_none(detailed),
    );
    let irradiance = ambient_light + sun_irradiance + local.diffuse;

    if floor_visible && visibility > 0.0 {
        let luma = vec3<f32>(0.2126, 0.7152, 0.0722);
        let sun_share = clamp(dot(sun_irradiance, luma) / max(dot(irradiance, luma), 1e-4), 0.0, 1.0);
        if sun_share > 0.001 {
            let caustic = caustic_gain(
                floor_pos,
                floor_depth,
                water.extinction.w,
                elapsed,
                visibility,
                floor_footprint,
            );
            scene *= 1.0 + (caustic - 1.0) * sun_share;
        }
    }

    let albedo = water.scatter.xyz;
    let in_scatter = albedo * irradiance * (BODY_SCATTER * (vec3<f32>(1.0) - body_transmittance));
    var refracted = scene * transmittance + in_scatter;
    if submerged {
        refracted = environment_gloss(refract_ray, sheen_roughness)
            * select(1.0, camera.lighting_params.w, realistic_lighting);
    }

    var reflected_direction = reflect(-view, flat_normal);
    if !submerged {
        reflected_direction = normalize(vec3<f32>(
            reflected_direction.x,
            max(reflected_direction.y, REFLECTION_HORIZON),
            reflected_direction.z,
        ));
    }
    let probes = reflection_probe_light(light_pos, flat_normal, reflected_direction, mirror_roughness);
    let sky = (probes.specular
        + environment_gloss(reflected_direction, mirror_roughness) * water_sky
            * (1.0 - probes.specular_weight))
        * select(1.0, camera.lighting_params.w, realistic_lighting);
    let cubemap_reflected = select(sky, albedo * ambient_light, submerged);
    let fresnel_cos = select(
        n_dot_v,
        clamp(abs(dot(refract_ray, geo)), 1.0e-4, 1.0),
        submerged,
    );
    var reflectance = clamp(
        environment_brdf(f0, min(sheen_roughness, FRESNEL_ROUGHNESS), fresnel_cos),
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );
    if submerged && total_internal {
        reflectance = vec3<f32>(1.0);
    } else {
        reflectance *= water.look.y;
    }
    var reflected = cubemap_reflected;
    let ssr_weight = (1.0 - smoothstep(0.55, 0.85, n_dot_v))
        * (1.0 - smoothstep(SSR_DISTANCE * 0.75, SSR_DISTANCE, cam_dist));
    let ssr_visible = ssr_weight * smoothstep(SSR_MIN_REFLECTANCE, SSR_MIN_REFLECTANCE * 2.0, reflectance.g);
    if ssr_visible > 0.01 && !submerged && frame.depth_params.z > 1.5 {
        let smooth_normal = normalize(mix(facing_geo, flat_normal, SSR_TRACE_DETAIL));
        let smooth_dir = reflect(-view, smooth_normal);
        let trace_direction = normalize(vec3<f32>(
            smooth_dir.x,
            max(smooth_dir.y, REFLECTION_HORIZON),
            smooth_dir.z,
        ));
        let distortion = (flat_normal.xz - smooth_normal.xz) * vec2<f32>(SSR_DISTORTION, -SSR_DISTORTION);
        let ssr = screen_reflection(in.world_pos, trace_direction, march_jitter(in.clip_pos.xy), distortion);
        reflected = mix(cubemap_reflected, ssr.rgb, ssr.a * ssr_visible);
    }

    var color = refracted * (vec3<f32>(1.0) - reflectance) + reflected * reflectance;

    let sss_strength = water.surface.y;
    if sss_strength > 0.0 && !submerged && sun_elevation > 0.0 {
        let toward_sun = normalize(vec3<f32>(sun.x, 0.0, sun.z) + vec3<f32>(0.0, 0.2, 0.0));
        let backlit = pow(clamp(dot(-view, toward_sun), 0.0, 1.0), 4.0);
        let thin = smoothstep(-0.1, 0.9, waves.crest);
        let side_on = pow(clamp(1.0 - dot(geo, view), 0.0, 1.0), 2.0);
        let glow = backlit * thin * (0.35 + 0.65 * side_on) * (0.4 + 0.6 * sun_elevation);
        color += water.scatter_color.rgb * camera.key_color.rgb
            * (glow * visibility * sss_strength * CREST_GLOW);
    }

    if !submerged {
        color += sun_specular(detailed, view, f0, sparkle_roughness)
            * camera.key_color.rgb
            * visibility;
    }
    color += local.specular;

    var relief = 0.5;
    if !submerged {
        let foam_width = water.scatter.w;
        let foam_detail = 1.0 - smoothstep(0.35, 1.6, surface_footprint);
        var foam = 0.0;
        let shore = water.look.z;
        let band = (1.0 - smoothstep(0.0, foam_width, foam_depth)) * min(shore, 1.0);
        let rough = smoothstep(0.2, 1.6, water.sea.z * 2.5);
        if band > 0.001 {
            let broken = (foam_noise(in.world_pos.xz, elapsed, foam_detail) - 0.5) * 0.7
                + waves.crest * 0.15;
            let lace = smoothstep(
                0.3,
                0.75,
                foam_noise(in.world_pos.xz * 3.1 + vec2<f32>(17.0, 5.0), elapsed * 1.7, foam_detail),
            );
            let seam = (1.0 - smoothstep(0.0, foam_width * 0.15, foam_depth))
                * mix(0.35, 0.55, rough)
                * min(shore, 1.0);
            let surf = smoothstep(0.45, 0.95, band * band + broken) * mix(lace, 1.0, band * band * rough);
            foam = min(
                surf * mix(0.45, 1.0, rough) * max(shore, 1.0) + seam,
                mix(0.5, FOAM_MAX, rough),
            );
        }
        let whitecap = water.surface.x * min(water.look.w, 1.0);
        if whitecap > 0.0 && waves.foam > 0.02 {
            let lace = mix(
                foam_noise(in.rest * 1.7 + vec2<f32>(31.0, 7.0), elapsed * 0.6, foam_detail),
                foam_noise(in.rest * 6.1 + vec2<f32>(3.0, 19.0), elapsed * 1.3, foam_detail),
                0.45 * foam_detail,
            );
            let coverage = waves.foam * whitecap;
            let torn = smoothstep(1.0 - coverage, 1.0 - coverage * 0.3, lace + coverage * 0.35);
            let body = smoothstep(0.0, 0.7, coverage) * (0.6 + 0.4 * lace);
            foam = max(foam, clamp(torn * body * 1.5, 0.0, FOAM_MAX));
        }
        if in.page.z > 0.5 && shore > 0.0 {
            let surf = surf_at(in.rest, page.w + water.level.x, to_shore);
            if surf.front + surf.wash > 0.01 {
                let bubbles = foam_noise(in.rest * 2.1, elapsed * 0.5, foam_detail);
                let strength = min(shore, 1.5);
                foam = max(foam, white_water(bubbles, surf.front * 1.1 * strength) * FOAM_MAX);
                foam = max(foam, white_water(bubbles, surf.wash * 0.5 * strength) * 0.6);
            }
        }
        let broken_up = max(max(page.z, stirred.z), fallen * 0.9) * min(water.look.w, 1.5);
        if broken_up > 0.02 {
            var pattern = 0.0;
            if fallen < 1.0 {
                pattern = carried(in.rest, flow, elapsed, foam_detail) * (1.0 - fallen);
            }
            if fallen > 0.0 {
                pattern += falling(in.world_pos, in.tilt, drop, foam_detail) * fallen;
            }
            relief = pattern;
            foam = max(foam, white_water(pattern, broken_up) * mix(FOAM_MAX, 0.94, broken_up));
            foam = max(foam, fallen * (0.5 + 0.3 * relief) * min(water.look.w, 1.0));
        }
        if foam > 0.001 {
            let shade = mix(1.0, smoothstep(0.1, 0.75, relief) * 0.45 + 0.6, clamp(broken_up, 0.0, 1.0));
            let foam_color = irradiance * 0.9 * shade * water.foam_color.rgb;
            color = mix(color, foam_color, foam * max(detail_fade, min(broken_up, 1.0)));
        }
    }

    color = apply_atmosphere(color, in.world_pos);
    if !submerged {
        let veil = mix(1.0, smoothstep(0.0, 0.15, page.w + 1.15 + (relief - 0.5) * 0.9), fallen);
        if veil <= 0.02 {
            discard;
        }
        let edge_alpha = smoothstep(0.0, FILM, floor_depth) * veil;
        if edge_alpha < 0.999 {
            let behind = textureSampleLevel(t_scene, s_scene, uv, 0.0).rgb;
            color = mix(behind, color, edge_alpha);
        }
    }
    var out: WaterOut;
    out.color = vec4<f32>(color, 1.0);
    let running = vec3<f32>(page.x, dot(page.xy, in.tilt), page.y);
    let down = -in.tilt / max(steepness * steepness, 1.0e-6);
    let speed = mix(SLIDE_SPEED, fall_speed(drop), smoothstep(0.0, SLIDE_TO, drop));
    let fall = vec3<f32>(down.x, -1.0, down.y) * speed;
    let run = mix(running, fall, fallen) * frame.time.z;
    let previous_clip = in.previous_clip - temporal.previous_view_proj * vec4<f32>(run, 0.0);
    let known = in.current_clip.w > 0.0 && previous_clip.w > 0.0;
    if known {
        let motion = in.current_clip.xy / in.current_clip.w - previous_clip.xy / previous_clip.w;
        out.motion = vec4<f32>(motion * temporal.motion_scale.xy, previous_clip.w, in.current_clip.w);
    } else {
        out.motion = vec4<f32>(0.0, 0.0, 0.0, max(in.current_clip.w, 0.0));
    }
    return out;
}
